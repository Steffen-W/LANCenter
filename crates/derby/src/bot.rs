//! Computergegner.
//!
//! Ein Bot sieht denselben Zustand wie jeder Mitspieler und liefert je Schritt eine
//! Eingabe. Er kennt weder Uhr noch Netz: Derselbe Startwert und dieselben Zustände
//! ergeben dieselben Eingaben.
//!
//! Alle paar Schritte überlegt er, wohin er will ([`Plan`]); dazwischen hält er Kurs. Meist
//! ist das der Punkt, an dem er sein Ziel abfängt. Ist es zu nah für einen harten Treffer,
//! setzt er zurück oder fährt vorbei und nimmt neuen Anlauf. Die schwere Stufe spielt den
//! Plan und einige Abwandlungen vorher mit der echten Fahrphysik durch ([`Bot::rehearse`]).
//! Im Rennen folgt er der Strecke ([`Bot::race`]).

use std::f32::consts::FRAC_1_SQRT_2;

use lancenter_realtime::{Level, Rng};

use crate::{
    BARRIER_RADIUS, Body, CAR_LENGTH, CHAMFER, CarClass, CarState, FULL_PATIENCE, FixtureKind,
    Input, Layout, Phase, PlayerId, Position, PropKind, Ramp, Side, State, Track, WRECK_POINTS,
    body::{Course, step, turn_between},
    class,
    contact::{cars_touch, level, side_towards},
};

/// Worin sich die Stufen unterscheiden. Der Ablauf ist für alle derselbe.
#[derive(Debug, Clone, Copy)]
struct Tuning {
    /// So viele Schritte hält der Bot an einem Plan fest, bevor er neu hinsieht.
    reaction: u8,
    /// Anteil des Höchsttempos, den er sich zutraut.
    pace: f32,
    /// So weit zielt er höchstens daneben, im Bogenmaß.
    blur: f32,
    /// Wie weit er die Fahrt seines Ziels vorausdenkt, als Anteil.
    lead: f32,
    /// Aus kürzerer Entfernung nimmt er erst Anlauf (Kacheln).
    run_up: f32,
    /// Ob er Fässern ausweicht.
    wary: bool,
    /// Ob er Gegner bevorzugt, hinter denen ein Fass steht.
    cunning: bool,
    /// So viele Schritte spielt er mehrere Möglichkeiten in Gedanken durch; 0 heißt, dass er
    /// dem ersten Gedanken folgt.
    foresight: u8,
}

impl Tuning {
    const fn of(level: Level) -> Self {
        match level {
            Level::Easy => Tuning {
                reaction: 26,
                pace: 0.65,
                blur: 0.35,
                lead: 0.2,
                run_up: 3.0,
                wary: false,
                cunning: false,
                foresight: 0,
            },
            Level::Medium => Tuning {
                reaction: 12,
                pace: 0.88,
                blur: 0.12,
                lead: 0.7,
                run_up: 3.0,
                wary: true,
                cunning: false,
                foresight: 0,
            },
            Level::Hard => Tuning {
                reaction: 5,
                pace: 1.0,
                blur: 0.0,
                lead: 0.3,
                run_up: 3.0,
                wary: true,
                cunning: true,
                foresight: 30,
            },
        }
    }
}

/// Langsamer als das gilt ein Auto als stehend (Kacheln pro Sekunde).
const CRAWL: f32 = 0.6;
/// Wer so viele Schritte Gas gibt und trotzdem steht, hat sich festgefahren.
const STALLED: u8 = 24;
/// Reichweite, in der ein Fass Autos mitnimmt, grob geschätzt.
const BLAST: f32 = 3.0;
/// Schaden eines Treffers, grob geschätzt: je Kachel pro Sekunde über dem harmlosen Schieben,
/// und was davon eine Front noch abbekommt.
const SHOVING: f32 = 3.0;
const HARM: f32 = 3.3;
const FRONT: f32 = 0.18;
/// So viel ist ein Treffer mehr wert, wenn die Untätigkeit schon bestraft wird.
const RELIEF: f32 = 30.0;
/// Wer weniger zum Aufprall beiträgt, bekommt dafür nichts.
const OWN_SHARE: f32 = 0.3;

/// Was der Bot bis zum nächsten Überlegen tut.
#[derive(Debug, Clone, Copy)]
struct Plan {
    /// Gewünschte Blickrichtung.
    heading: f32,
    /// Gewünschtes Tempo; negativ heißt rückwärts.
    speed: f32,
    nitro: bool,
}

/// Steuert ein Auto.
#[derive(Debug)]
pub struct Bot {
    tuning: Tuning,
    rng: Rng,
    /// Eigene Vorlieben unter fast gleich guten Zielen, damit nicht alle dasselbe jagen.
    taste: u32,
    class: CarClass,
    /// Runde, für die `class` gewählt wurde.
    round: Option<u16>,
    target: Option<PlayerId>,
    /// Wohin es ohne Gegner geht.
    stroll: Option<Position>,
    plan: Option<Plan>,
    /// Schritte bis zum nächsten Überlegen.
    wait: u8,
    /// So viele Schritte lang bewegt sich das Auto schon nicht, obwohl es soll.
    stalled: u8,
}

impl Bot {
    /// Derselbe Startwert ergibt bei gleichem Verlauf dieselben Eingaben.
    pub fn new(level: Level, seed: u64) -> Self {
        Self::tuned(Tuning::of(level), seed)
    }

    fn tuned(tuning: Tuning, seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        Self {
            tuning,
            taste: rng.draw(),
            class: rng.pick(&CarClass::ALL).unwrap_or_default(),
            rng,
            round: None,
            target: None,
            stroll: None,
            plan: None,
            wait: 0,
            stalled: 0,
        }
    }

    /// Eingabe für den nächsten Schritt. `body` ist das eigene Auto, bei Mitspielern über
    /// das Netz das vorhergesagte.
    pub fn step(&mut self, state: &State, me: PlayerId, body: Body) -> Input {
        if self.round.is_some_and(|round| round != state.round) {
            // Jede Runde ein anderes Auto; vor dem Start gilt die Wahl noch.
            self.class = self.rng.pick(&CarClass::ALL).unwrap_or_default();
        }
        // Erst ab dem zweiten Schritt, siehe `World::apply`.
        let ready = state.phase == Phase::Waiting && self.round == Some(state.round);
        self.round = Some(state.round);
        let me = state.car(me).filter(|me| me.drives());
        let stands = matches!(state.phase, Phase::Waiting | Phase::Countdown { .. });
        let Some(me) = me.filter(|_| !stands) else {
            (self.target, self.stroll, self.plan) = (None, None, None);
            // Nicht alle fahren im selben Augenblick los.
            (self.wait, self.stalled) = (self.whim(0) as u8 % self.tuning.reaction, 0);
            return Input::default().with_class(self.class).with_ready(ready);
        };

        let stands = self.plan.is_some() && body.speed() < CRAWL;
        self.stalled = if stands { self.stalled.saturating_add(1) } else { 0 };
        if self.stalled > STALLED {
            self.stalled = 0;
            self.plan = Some(self.break_free(state, me, body));
        } else if let Some(wait) = self.wait.checked_sub(1) {
            self.wait = wait;
        } else {
            // Ungleiche Pausen, damit gleichartige Bots nicht im Gleichschritt fahren.
            let reaction = u32::from(self.tuning.reaction);
            self.wait = (reaction + self.rng.draw() % (reaction / 2 + 1)) as u8;
            self.plan = Some(if let Some(track) = state.layout.track() {
                // Auf der Strecke kommt alle halbe Sekunde eine Kurve.
                self.wait /= 3;
                self.race(track, state, me, body)
            } else {
                let plan = self.think(state, me, body);
                self.rehearse(state, me, body, plan)
            });
        }
        let track = state.layout.track();
        let fell = track.is_some_and(|track| track.has_fallen(me.gates, &body));
        let input = self.plan.map_or(Input::default(), |plan| drive(plan, body));
        // Von unten kommt er nicht mehr hinauf, sondern nur mit Zurücksetzen.
        input.with_class(self.class).with_reset(fell)
    }

    /// Folgt der Strecke auf einer eigenen Spur und bremst vor Kurven.
    fn race(&mut self, track: &Track, state: &State, me: &CarState, body: Body) -> Plan {
        let ground =
            Ground { state, me: me.id, height: body.height, class: me.class, tuning: self.tuning };
        // Auch die leichte Stufe soll nicht hinterherschleichen.
        let top = me.class.tuning_on(state.layout).speed * (0.35 + 0.65 * self.tuning.pace);
        let look = 2.5 + 0.4 * body.speed();
        let (mut goal, (x, y)) = track.ahead(me.gates, body.position, look);
        // Ohne Geländer bleibt er in der Mitte.
        let is_bare = track.build(track.piece(me.gates, goal)).bare;
        let spread = (track.width / 2.0 - 1.6) * if is_bare { 0.3 } else { 1.0 };
        let lane = f32::from(self.whim(u32::from(me.gates))) / 32767.5 - 1.0;
        goal = Position { x: goal.x - y * lane * spread, y: goal.y + x * lane * spread };
        if let Some(gate) = track.next_gate(me.gates)
            && track.has_missed(me.gates, body.position)
        {
            // Zurück vor das Tor, sonst zählt keines mehr.
            let (x, y) = gate.direction;
            goal = Position { x: gate.position.x - x * 4.0, y: gate.position.y - y * 4.0 };
        }
        let (dx, dy) = delta(body.position, goal);
        let blur = 0.6 * self.tuning.blur * self.whim_now();
        let mut heading = ground.way_towards(body, dy.atan2(dx) + blur, dx.hypot(dy));
        if self.tuning.cunning
            && let Some(rival) = ground.rival_ahead(body, heading)
        {
            // Wer direkt vor der Haube fährt, bekommt einen Stoß mit.
            heading = rival;
        }
        let turn = turn_between(body.heading, heading).abs();
        let (_, (x, y)) = track.ahead(me.gates, body.position, look + 0.45 * body.speed());
        let curve = turn_between(body.heading, y.atan2(x)).abs().max(turn);
        // Sehr schnelle Autos reizt er lange nicht aus, sonst gewännen sie fast jedes Rennen.
        let nerve = 1.0 - 0.04 * (me.class.tuning_on(state.layout).speed - 15.0).max(0.0);
        let limit = nerve * safe_speed(state.layout, track, me.gates, &body);
        let nitro = curve < 0.3
            && limit > 1.2 * body.speed()
            && me.nitro > if me.boosting { 0 } else { 30 };
        Plan { heading, speed: (top * (1.25 - 0.5 * curve).clamp(0.4, 1.0)).min(limit), nitro }
    }

    /// Entscheidet, wohin es als Nächstes geht.
    fn think(&mut self, state: &State, me: &CarState, body: Body) -> Plan {
        let top = me.class.tuning().speed;
        let ground =
            Ground { state, me: me.id, height: body.height, class: me.class, tuning: self.tuning };
        let Some(chase) = self.choose(state, me, body) else {
            return self.cruise(&ground, body, top);
        };
        self.target = Some(chase.rival);
        let ahead = turn_between(body.heading, chase.heading).abs();
        let speed = body.forward_speed();
        if chase.distance < self.tuning.run_up {
            if ahead < 1.2 && speed < 0.4 * top {
                // Nase an Blech: Ohne Anlauf richtet der Stoß nichts an.
                let (x, y) = body.forward();
                if ground.clearance(body.position, (-x, -y)) > me.class.size().0 {
                    self.wait = self.pause(38);
                    return Plan { heading: chase.heading, speed: -top, nitro: false };
                }
            } else if ahead > 1.2 {
                // Es liegt im eigenen Wendekreis: erst Abstand gewinnen, dann umdrehen.
                let heading = ground.way_towards(body, body.heading, f32::MAX);
                return Plan { heading, speed: top * self.tuning.pace, nitro: false };
            }
        }
        let blur = self.tuning.blur * self.whim_now();
        let heading = ground.way_towards(body, chase.heading + blur, chase.distance);
        let turn = turn_between(body.heading, heading).abs();
        let aligned = turn < 0.25 && turn_between(heading, chase.heading).abs() < 0.35;
        let nitro = aligned
            && chase.distance > 1.5
            && chase.distance < 11.0
            && me.nitro > if me.boosting { 0 } else { 25 };
        Plan { heading, speed: top * self.tuning.pace * bend(turn), nitro }
    }

    /// Spielt den Plan und einige Abwandlungen durch und nimmt, was am meisten einbringt.
    /// Von den anderen nimmt er an, dass sie weiterfahren wie bisher.
    fn rehearse(&self, state: &State, me: &CarState, body: Body, plan: Plan) -> Plan {
        let near = |car: &CarState| car.body.position.distance(body.position) < 10.0;
        let rivals: Vec<_> =
            state.cars.iter().filter(|car| car.id != me.id && car.drives() && near(car)).collect();
        if self.tuning.foresight == 0 || rivals.is_empty() {
            return plan;
        }
        let top = me.class.tuning().speed;
        let turned = |angle: f32| Plan { heading: plan.heading + angle, speed: top, nitro: false };
        let boosted = Plan { speed: top, nitro: me.nitro > 0, ..plan };
        let back = Plan { speed: -top, ..plan };
        let straight = Plan { heading: body.heading, speed: top, nitro: false };
        let course = state.course(me);
        // Bei Gleichstand gilt der ursprüngliche Plan.
        let mut best = (self.outcome((me, course), body, plan, &rivals) + 0.5, plan);
        for other in
            [boosted, turned(0.35), turned(-0.35), turned(0.9), turned(-0.9), straight, back]
        {
            let value = self.outcome((me, course), body, other, &rivals);
            if value > best.0 {
                best = (value, other);
            }
        }
        best.1
    }

    /// Was ein Plan bis zum ersten Zusammenstoß einbringt, in Prozent Zustand.
    fn outcome(
        &self,
        (me, course): (&CarState, Course),
        mut body: Body,
        plan: Plan,
        rivals: &[&CarState],
    ) -> f32 {
        let ticks = self.tuning.foresight;
        for tick in 1..=ticks {
            body = step(body, drive(plan, body), course);
            if !tick.is_multiple_of(2) {
                continue;
            }
            for rival in rivals {
                let there = rival.body.coasting(f32::from(tick));
                let Some(touch) = cars_touch(&body, &there) else { continue };
                let haste = 1.0 - 0.5 * f32::from(tick) / f32::from(ticks);
                let value = haste * worth((me, &body), (rival, &there), touch.normal);
                return value - if plan.nitro { 1.0 } else { 0.0 };
            }
        }
        // Noch kein Treffer: Gut ist, wer Tempo hat und auf sein Ziel zeigt.
        let target = rivals.iter().find(|rival| Some(rival.id) == self.target);
        let facing = target.map_or(0.0, |rival| {
            let there = rival.body.coasting(f32::from(ticks));
            let (dx, dy) = delta(body.position, there.position);
            turn_between(body.heading, dy.atan2(dx)).cos()
        });
        0.3 * body.speed() + 2.5 * facing - if plan.nitro { 4.0 } else { 0.0 }
    }

    /// Das lohnendste Ziel und wo es abzufangen ist.
    fn choose(&self, state: &State, me: &CarState, body: Body) -> Option<Chase> {
        let rivals = || state.cars.iter().filter(|car| car.id != me.id && car.drives());
        let best = rivals().map(|car| car.points).max().unwrap_or(0);
        // Wird die Untätigkeit gleich bestraft, ist der Nächste der Beste.
        let urgent = me.idle_warning().is_some();
        let top = me.class.tuning().speed * self.tuning.pace;
        rivals()
            .map(|rival| {
                let there = self.intercept(body, rival.body, top);
                let (dx, dy) = delta(body.position, there);
                let distance = dx.hypot(dy);
                let heading = dy.atan2(dx);
                let turn = turn_between(body.heading, heading).abs();
                // Kosten in Sekunden: Wenden und Fahrt.
                let mut cost = distance / top + turn * 0.45;
                if !urgent {
                    // Seite und Heck stecken ein, die Front teilt aus.
                    let angle = turn_between(rival.body.heading, heading);
                    cost += 0.7 * (-angle.cos()).max(0.0) - 0.6 * angle.sin().abs();
                    cost -= 0.9 * (1.0 - rival.condition());
                    cost -= if rival.points == best && best > me.points { 0.4 } else { 0.0 };
                    // Wen schon andere bedrängen, den lässt man ihnen eher.
                    let crowd = rivals()
                        .filter(|car| car.id != rival.id)
                        .filter(|car| car.body.position.distance(rival.body.position) < 3.0)
                        .count();
                    cost += 0.35 * crowd as f32;
                    cost += f32::from(self.whim(u32::from(rival.id.0))) / 65535.0;
                    if self.tuning.cunning && barrel_behind(state, rival, (dx, dy)) {
                        cost -= 0.8;
                    }
                }
                if self.target == Some(rival.id) {
                    cost -= 0.5;
                }
                (cost, Chase { rival: rival.id, heading, distance })
            })
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
            .map(|(_, chase)| chase)
    }

    /// Wo das eigene Auto auf das andere trifft, wenn beide so weiterfahren.
    fn intercept(&self, body: Body, rival: Body, top: f32) -> Position {
        let closing = body.speed().max(0.75 * top).max(1.0);
        let mut there = rival.position;
        for _ in 0..2 {
            let seconds = (body.position.distance(there) / closing).min(1.2) * self.tuning.lead;
            there = Position {
                x: rival.position.x + rival.velocity.0 * seconds,
                y: rival.position.y + rival.velocity.1 * seconds,
            }
            .clamped();
        }
        there
    }

    /// Fährt ohne Gegner durch die Arena, von einem zufälligen Punkt zum nächsten.
    fn cruise(&mut self, ground: &Ground, body: Body, top: f32) -> Plan {
        self.target = None;
        let goal = self.stroll.filter(|goal| goal.distance(body.position) > 3.0);
        let goal = goal.unwrap_or_else(|| {
            let mut within = |size: f32| {
                let part = (self.rng.draw() >> 16) as f32 / 65535.0;
                size * (0.2 + 0.6 * part)
            };
            let layout = ground.state.layout;
            let (width, height) = layout.size();
            let mut any = || Position { x: within(width), y: within(height) };
            let goal = any();
            // Nicht mitten in ein Haus.
            if layout.site().is_none_or(|site| site.is_clear(goal, 1.5)) { goal } else { any() }
        });
        self.stroll = Some(goal);
        let (dx, dy) = delta(body.position, goal);
        let heading = ground.way_towards(body, dy.atan2(dx), dx.hypot(dy));
        let turn = turn_between(body.heading, heading).abs();
        Plan { heading, speed: top * self.tuning.pace * 0.8 * bend(turn), nitro: false }
    }

    /// Das Auto steht, obwohl es fahren soll: in die Gegenrichtung, mit der Nase dorthin,
    /// wo Platz ist.
    fn break_free(&mut self, state: &State, me: &CarState, body: Body) -> Plan {
        let ground =
            Ground { state, me: me.id, height: body.height, class: me.class, tuning: self.tuning };
        let backwards = self.plan.is_none_or(|plan| plan.speed > 0.0);
        self.wait = self.pause(34);
        let top = me.class.tuning().speed;
        let heading = ground.widest(body);
        Plan { heading, speed: if backwards { -top } else { top }, nitro: false }
    }

    /// Ungefähr so viele Schritte.
    fn pause(&mut self, ticks: u8) -> u8 {
        ticks + (self.rng.draw() % 16) as u8
    }

    /// Vorliebe von 0 bis 65535, für jeden Bot eine andere Verteilung.
    fn whim(&self, choice: u32) -> u16 {
        ((choice ^ self.taste).wrapping_mul(0x9E37_79B1) >> 16) as u16
    }

    /// Laune des Augenblicks von -1 bis 1.
    fn whim_now(&mut self) -> f32 {
        (self.rng.draw() >> 16) as f32 / 32767.5 - 1.0
    }
}

/// Ein Gegner und wo er abzufangen ist.
#[derive(Debug, Clone, Copy)]
struct Chase {
    rival: PlayerId,
    heading: f32,
    distance: f32,
}

fn delta(from: Position, to: Position) -> (f32, f32) {
    (to.x - from.x, to.y - from.y)
}

/// Anteil des Tempos, mit dem sich so weit einlenken lässt. Langsamer ist der Kreis enger.
fn bend(turn: f32) -> f32 {
    (1.25 - 0.5 * turn).clamp(0.45, 1.0)
}

/// Höchstes Tempo, mit dem das Auto die Kurven vor sich noch bekommt, wenn es rechtzeitig
/// bremst.
pub(crate) fn safe_speed(layout: Layout, track: &Track, gates: u8, body: &Body) -> f32 {
    /// So lang ist ein Stück, dessen Krümmung zählt, und so viele davon sieht er voraus.
    const PIECE: f32 = 2.0;
    const PIECES: u8 = 9;
    /// Anteile von Haftung und Bremse, auf die er sich verlässt.
    const HOLD: f32 = 0.95;
    const BRAKING: f32 = 0.75;
    let class::Tuning { slide, brake, .. } = body.class.tuning_on(layout);
    let facing = |distance: f32| {
        let (_, (x, y)) = track.ahead(gates, body.position, distance);
        y.atan2(x)
    };
    (0..PIECES)
        .map(|piece| {
            let distance = f32::from(piece) * PIECE;
            // Über drei Stücke gemittelt, sonst zählte jeder Knick des Wegs einzeln.
            let turn = turn_between(facing(distance), facing(distance + 3.0 * PIECE)).abs();
            let bend = turn / (3.0 * PIECE);
            let slowest = HOLD * slide / bend.max(1e-3);
            (slowest + 2.0 * BRAKING * brake * distance).sqrt()
        })
        .fold(f32::INFINITY, f32::min)
}

/// Ob ein Stoß in diese Richtung den Gegner in ein Fass schiebt.
fn barrel_behind(state: &State, rival: &CarState, (dx, dy): (f32, f32)) -> bool {
    let push = dy.atan2(dx);
    state.props.iter().filter(|prop| prop.kind == PropKind::Barrel).any(|barrel| {
        let (bx, by) = delta(rival.body.position, barrel.spot.position());
        bx.hypot(by) < BLAST && turn_between(push, by.atan2(bx)).abs() < 0.5
    })
}

/// Was ein Zusammenstoß einbringt: angerichteter Schaden und Abschuss, abzüglich des eigenen
/// Schadens. Die Normale zeigt vom eigenen Auto zum anderen.
fn worth(
    (me, body): (&CarState, &Body),
    (rival, there): (&CarState, &Body),
    (x, y): (f32, f32),
) -> f32 {
    let mine = (body.velocity.0 * x + body.velocity.1 * y).max(0.0);
    let theirs = -(there.velocity.0 * x + there.velocity.1 * y).min(0.0);
    let force = (mine + theirs - SHOVING).max(0.0) * HARM;
    let share = OWN_SHARE * (mine + theirs);
    let weight = (me.class.tuning().mass / rival.class.tuning().mass).sqrt();
    let gain = if mine > share { force * exposure(there, (-x, -y)) * weight } else { 0.0 };
    let wreck = if gain >= f32::from(rival.health) { f32::from(WRECK_POINTS) } else { 0.0 };
    let loss = if theirs > share { force * exposure(body, (x, y)) / weight } else { 0.0 };
    // Je länger der letzte Treffer her ist, desto mehr zählt irgendeiner.
    let hunger = 1.0 - f32::from(me.patience.min(FULL_PATIENCE)) / f32::from(FULL_PATIENCE);
    let relief = if gain >= 1.0 { RELIEF * hunger } else { 0.0 };
    gain + wreck + relief - 0.7 * loss
}

/// Wie viel die Seite einsteckt, die in diese Richtung zeigt.
fn exposure(body: &Body, direction: (f32, f32)) -> f32 {
    if side_towards(body, direction) == Side::Front { FRONT } else { 1.0 }
}

/// Steuert auf den Plan zu.
fn drive(plan: Plan, body: Body) -> Input {
    let turn = turn_between(body.heading, plan.heading);
    let along = body.forward_speed();
    // Rückwärts dreht derselbe Einschlag das Auto andersherum. Im Stand zählt, wohin es
    // gleich geht.
    let backwards = if along.abs() < CRAWL { plan.speed < 0.0 } else { along < 0.0 };
    let sense = if backwards { -1.0 } else { 1.0 };
    let steering = sense * (turn * 2.5 - body.spin * 0.15);
    // Mit Nitro geht es über das gewünschte Tempo hinaus, sonst wäre es verschenkt.
    let throttle = if plan.nitro { 1.0 } else { (plan.speed - along) * 1.5 };
    Input::new(throttle, steering).with_nitro(plan.nitro)
}

/// Was dem Auto im Weg steht.
struct Ground<'a> {
    state: &'a State,
    me: PlayerId,
    /// Höhe des eigenen Autos: Was darüber oder darunter ist, steht nicht im Weg.
    height: f32,
    class: CarClass,
    tuning: Tuning,
}

impl Ground<'_> {
    /// Richtung nahe der gewünschten, in der auf den nächsten `distance` Kacheln nichts
    /// im Weg steht.
    fn way_towards(&self, body: Body, wish: f32, distance: f32) -> f32 {
        const STEP: f32 = 0.28;
        let look = distance.min(2.5 + 0.45 * body.speed());
        let rate = |offset: f32| {
            let heading = wish + offset;
            let direction = (heading.cos(), heading.sin());
            let blocked = 1.0 - (self.clearance(body.position, direction) / look).min(1.0);
            let detour = turn_between(body.heading, heading).abs();
            (offset.abs() + 0.15 * detour + 4.0 * blocked, heading)
        };
        (-6_i8..=6)
            .map(|step| rate(f32::from(step) * STEP))
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
            .map_or(wish, |(_, heading)| heading)
    }

    /// Die Richtung mit dem meisten Platz. Sie hängt nur vom Ort ab: Wer rangiert, dreht
    /// sich mit jedem Zug weiter in dieselbe.
    fn widest(&self, body: Body) -> f32 {
        let eighth = std::f32::consts::FRAC_PI_4;
        (0_u8..8)
            .map(|step| f32::from(step) * eighth)
            .map(|heading| (self.clearance(body.position, (heading.cos(), heading.sin())), heading))
            .max_by(|(a, _), (b, _)| a.total_cmp(b))
            .map_or(body.heading, |(_, heading)| heading)
    }

    /// Richtung zum nächsten Gegner, der fast genau in Fahrtrichtung liegt.
    fn rival_ahead(&self, body: Body, heading: f32) -> Option<f32> {
        self.state
            .cars
            .iter()
            .filter(|car| car.id != self.me && car.drives())
            .filter(|car| level(car.body.height, self.height))
            .map(|car| delta(body.position, car.body.position))
            .filter(|(dx, dy)| dx.hypot(*dy) < 4.0)
            .map(|(dx, dy)| dy.atan2(dx))
            .find(|&towards| turn_between(heading, towards).abs() < 0.3)
    }

    /// Wracks und Hindernisse, die es zu meiden gilt: Mitte und Halbmesser.
    fn loose(&self) -> impl Iterator<Item = (Position, f32)> {
        let State { cars, props, .. } = self.state;
        let wrecks = cars
            .iter()
            .filter(|car| car.id != self.me && car.present && !car.drives())
            .filter(|car| level(car.body.height, self.height))
            .map(|car| (car.body.position, car.class.size().0 / 2.0));
        // Kisten halten niemanden auf.
        let props = props
            .iter()
            .filter(|prop| level(prop.height(), self.height))
            .filter(|prop| match prop.kind {
                PropKind::Tyres => true,
                PropKind::Crate => false,
                PropKind::Barrel => self.tuning.wary,
            })
            .map(|prop| (prop.spot.position(), prop.kind.radius()));
        // Glas, Zäune und Buden halten ihn nicht auf, Zapfsäulen und Tanks sind zu gefährlich.
        let ruins = self.state.ruins;
        let fixtures = self.state.layout.site().map_or(&[][..], |site| &site.fixtures);
        let fixtures = fixtures
            .iter()
            .enumerate()
            .filter(move |&(number, _)| !ruins.contains(number))
            .filter(|(_, fixture)| match fixture.kind {
                FixtureKind::Pump | FixtureKind::Tank => self.tuning.wary,
                kind => kind.is_sturdy(),
            })
            .map(|(_, fixture)| (fixture.middle(), fixture.kind.radius()));
        wrecks.chain(props).chain(fixtures)
    }

    /// So weit kommt das Auto von hier in diese Richtung (Länge 1), bis etwas im Weg steht.
    fn clearance(&self, from: Position, direction: (f32, f32)) -> f32 {
        let pillars =
            self.state.layout.pillars().iter().map(|pillar| (pillar.position, pillar.radius));
        // Eine Leitplanke ist für den Blick nach vorn eine dichte Reihe von Pfosten.
        let posts = self.state.layout.track().map_or(&[][..], |track| &track.barriers);
        // Die Rückseite einer Schanze fehlt hier, sonst führe niemand hinauf.
        let sides = self.state.layout.ramps().iter().flat_map(Ramp::sides);
        let houses = self.state.layout.site().map_or(&[][..], |site| &site.barriers);
        let posts = posts
            .iter()
            .chain(houses)
            .copied()
            .chain(sides)
            .filter(|barrier| barrier.blocks(self.height))
            .map(|barrier| (barrier.from, BARRIER_RADIUS));
        let (length, width) = self.class.size();
        // Wie viel länger es ist als die Autos, auf die alle Abstände abgestimmt sind.
        let nose = (length - CAR_LENGTH) / 2.0;
        pillars
            .chain(posts)
            .chain(self.loose())
            .map(|(center, radius)| reach(from, direction, center, radius + 0.6 * width))
            .fold(to_wall(self.state.layout, from, direction), f32::min)
            - nose
    }
}

/// Weg bis zu einem Kreis; unendlich, wenn er danebenliegt.
fn reach(from: Position, (x, y): (f32, f32), center: Position, radius: f32) -> f32 {
    let (dx, dy) = delta(from, center);
    let (along, aside) = (dx * x + dy * y, (dy * x - dx * y).abs());
    if along <= 0.0 || aside >= radius {
        return f32::INFINITY;
    }
    (along - (radius * radius - aside * aside).sqrt()).max(0.0)
}

/// Weg bis zum Rand der Arena, abzüglich der eigenen Nase.
fn to_wall(layout: Layout, from: Position, (x, y): (f32, f32)) -> f32 {
    let (width, height) = layout.size();
    let (half_width, half_height) = (width / 2.0, height / 2.0);
    let (px, py) = (from.x - half_width, from.y - half_height);
    let corner = (half_width + half_height - CHAMFER) * FRAC_1_SQRT_2;
    let slant = FRAC_1_SQRT_2;
    // Je Achse zwei gegenüberliegende Wände.
    [
        (1.0, 0.0, half_width),
        (0.0, 1.0, half_height),
        (slant, slant, corner),
        (slant, -slant, corner),
    ]
    .into_iter()
    .map(|(nx, ny, wall)| {
        let (from_middle, outwards) = (px * nx + py * ny, x * nx + y * ny);
        let room = wall - CAR_LENGTH / 2.0 - from_middle * outwards.signum();
        room.max(0.0) / outwards.abs().max(1e-3)
    })
    .fold(f32::INFINITY, f32::min)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EventKind, FULL_HEALTH, RACE_TICKS, ROUND_TICKS, TICK_RATE, World};
    use Level::{Easy, Hard, Medium};
    use lancenter_realtime::World as _;
    use std::time::Instant;

    /// Was in einem Spiel unter Bots geschehen ist, je Platz in der Reihenfolge der Stufen.
    #[derive(Debug, Default, PartialEq)]
    struct Tally {
        wins: Vec<u32>,
        draws: u32,
        /// Punkte aus allen beendeten Runden.
        points: Vec<u32>,
        /// Totalschäden, und davon solche, die niemandes Verdienst waren.
        wrecks: Vec<u32>,
        unearned: u32,
        /// Treffer an anderen.
        hits: Vec<u32>,
        /// Schritte in beendeten Runden, ohne den Countdown.
        playing: u32,
        /// Längste Zeit, die ein fahrendes Auto auf der Stelle stand.
        idle: u32,
    }

    impl Tally {
        fn new(seats: usize) -> Self {
            let per_seat = || vec![0; seats];
            Self {
                wins: per_seat(),
                points: per_seat(),
                wrecks: per_seat(),
                hits: per_seat(),
                ..Self::default()
            }
        }

        fn add(&mut self, other: &Self) {
            let add = |a: &mut Vec<u32>, b: &[u32]| a.iter_mut().zip(b).for_each(|(a, b)| *a += b);
            add(&mut self.wins, &other.wins);
            add(&mut self.points, &other.points);
            add(&mut self.wrecks, &other.wrecks);
            add(&mut self.hits, &other.hits);
            self.draws += other.draws;
            self.unearned += other.unearned;
            self.playing += other.playing;
            self.idle = self.idle.max(other.idle);
        }

        fn rounds(&self) -> u32 {
            self.wins.iter().sum::<u32>() + self.draws
        }

        fn wrecked(&self) -> u32 {
            self.wrecks.iter().sum()
        }
    }

    /// Lässt Bots dieser Stufen so viele Runden gegeneinander fahren.
    fn play(levels: &[Level], seed: u64, rounds: u32) -> Tally {
        let tunings: Vec<_> = levels.iter().map(|&level| Tuning::of(level)).collect();
        compete(&tunings, seed, rounds)
    }

    fn compete(levels: &[Tuning], seed: u64, rounds: u32) -> Tally {
        let mut world = World::new(seed);
        let mut bots: Vec<_> = (0..)
            .zip(levels)
            .map(|(seat, &level)| (world.spawn().unwrap(), Bot::tuned(level, seed * 31 + seat)))
            .collect();
        let mut tally = Tally::new(levels.len());
        let mut still = vec![(Position { x: 0.0, y: 0.0 }, 0); levels.len()];
        let mut state = world.state();
        let mut heard: Vec<crate::Event> = Vec::new();
        let mut waited = 0;
        while tally.rounds() < rounds {
            for (id, bot) in &mut bots {
                let body = state.car(*id).unwrap().body;
                world.apply(*id, bot.step(&state, *id, body));
            }
            world.advance();
            let next = world.state();
            for event in next.events.iter().filter(|event| !heard.contains(event)) {
                match event.kind {
                    EventKind::Hit { by, .. } => tally.hits[usize::from(by.0)] += 1,
                    EventKind::Wrecked { victim, by } => {
                        tally.wrecks[usize::from(victim.0)] += 1;
                        tally.unearned += u32::from(by.is_none());
                    }
                    _ => {}
                }
            }
            heard.clone_from(&next.events);
            let playing = matches!(next.phase, Phase::Playing { .. });
            tally.playing += u32::from(playing);
            for (seat, car) in next.cars.iter().enumerate() {
                let (last, since) = &mut still[seat];
                if playing && car.drives() && car.body.position.distance(*last) < 1.0 {
                    *since += 1;
                    tally.idle = tally.idle.max(*since);
                } else {
                    (*last, *since) = (car.body.position, 0);
                }
            }
            if let (Phase::Playing { .. }, Phase::Over { winner, .. }) = (state.phase, next.phase) {
                match winner {
                    Some(winner) => tally.wins[usize::from(winner.0)] += 1,
                    None => tally.draws += 1,
                }
                for (sum, car) in tally.points.iter_mut().zip(&next.cars) {
                    *sum += u32::from(car.points);
                }
                waited = 0;
            }
            waited += 1;
            assert!(waited < 2 * u32::from(ROUND_TICKS), "Runde {} endet nicht", next.round);
            state = next;
        }
        tally
    }

    /// Summe über mehrere Spiele mit verschiedenen Startwerten.
    fn series(levels: &[Level], seeds: u64, rounds: u32) -> Tally {
        let mut total = Tally::new(levels.len());
        (0..seeds).for_each(|seed| total.add(&play(levels, seed, rounds)));
        total
    }

    /// Zwei gegen zwei, jede Stufe einmal auf jedem Platz: Siege und Punkte der ersten und
    /// der zweiten Stufe.
    fn duel(low: Level, high: Level, seeds: u64, rounds: u32) -> ([u32; 2], [u32; 2]) {
        let there = series(&[low, high, low, high], seeds, rounds);
        let back = series(&[high, low, high, low], seeds, rounds);
        let both = |there: &[u32], back: &[u32]| {
            [there[0] + there[2] + back[1] + back[3], there[1] + there[3] + back[0] + back[2]]
        };
        (both(&there.wins, &back.wins), both(&there.points, &back.points))
    }

    /// Fährt einen einzelnen Bot von einer Stelle aus los und liefert, wie weit er kommt.
    fn escape(level: Level, place: Body) -> f32 {
        let mut world = World::new(3);
        let me = world.spawn().unwrap();
        let mut bot = Bot::new(level, 5);
        let mut state = world.state();
        state.cars[0].body = place;
        let course = state.course(&state.cars[0]);
        let mut body = place;
        let mut farthest = 0.0_f32;
        for _ in 0..5 * TICK_RATE {
            state.cars[0].body = body;
            body = crate::body::step(body, bot.step(&state, me, body), course);
            farthest = farthest.max(body.position.distance(place.position));
        }
        farthest
    }

    #[test]
    fn the_same_seed_plays_the_same_game() {
        let levels = [Easy, Medium, Hard, Hard];
        assert_eq!(play(&levels, 7, 1), play(&levels, 7, 1));
        assert_ne!(play(&levels, 7, 1), play(&levels, 8, 1));
    }

    #[test]
    fn a_full_field_of_bots_wrecks_cars_and_ends_every_round() {
        let total = series(&[Hard, Medium, Easy, Hard, Medium, Easy, Hard, Medium], 3, 1);
        assert_eq!(total.rounds(), 3);
        assert!(total.wrecked() >= 6, "{total:?}");
        assert!(total.hits.iter().all(|&hits| hits > 0), "{total:?}");
        // Niemand bleibt hängen. Mit kaputtem Motor zwischen Wrack und Rand zu rangieren,
        // dauert aber seine Zeit.
        assert!(total.idle < 12 * TICK_RATE, "{total:?}");
    }

    #[test]
    fn bots_of_every_level_hit_each_other() {
        for level in Level::ALL {
            let total = play(&[level; 3], 1, 1);
            assert!(total.hits.iter().sum::<u32>() >= 5, "{level:?} {total:?}");
            assert!(total.idle < 8 * TICK_RATE, "{level:?} {total:?}");
        }
    }

    #[test]
    fn bots_free_themselves_from_walls_and_corners() {
        let quarter = std::f32::consts::FRAC_PI_2;
        for level in Level::ALL {
            for (x, y, heading) in [
                (1.2, 10.0, 2.0 * quarter),
                (30.8, 10.0, 0.0),
                (16.0, 1.2, -quarter),
                (2.6, 2.6, -1.5 * quarter),
                (29.4, 17.4, 0.5 * quarter),
                // Längs an der Wand.
                (16.0, 19.3, 0.0),
            ] {
                let way = escape(level, Body::resting(Position { x, y }, heading));
                assert!(way > 6.0, "{level:?} kommt von {x}, {y} nur {way} Kacheln weit");
            }
        }
    }

    #[test]
    fn a_lone_bot_keeps_moving() {
        for level in Level::ALL {
            let mut world = World::new(9);
            let me = world.spawn().unwrap();
            let mut bot = Bot::new(level, 9);
            let (mut way, mut last) = (0.0, world.state().cars[0].body.position);
            for _ in 0..20 * TICK_RATE {
                let state = world.state();
                let body = state.cars[0].body;
                way += body.position.distance(last);
                last = body.position;
                world.apply(me, bot.step(&state, me, body));
                world.advance();
            }
            assert!(way > 60.0, "{level:?} fuhr in 20 s nur {way} Kacheln");
        }
    }

    /// Zwei gleiche Bots, gespiegelt aufgestellt, sollen sich nicht gespiegelt bewegen.
    #[test]
    fn equal_bots_choose_different_targets() {
        let mut world = World::new(1);
        let ids: Vec<_> = (0..8).map(|_| world.spawn().unwrap()).collect();
        let mut state = world.state();
        state.phase = Phase::Playing { ticks_left: 1000 };
        state.cars.iter_mut().for_each(|car| {
            (car.health, car.class) = (FULL_HEALTH, CarClass::Medium);
        });
        let mut chosen = Vec::new();
        for &id in &ids {
            let mut bot = Bot::new(Hard, 100 + u64::from(id.0));
            let body = state.car(id).unwrap().body;
            for _ in 0..12 {
                bot.step(&state, id, body);
            }
            chosen.extend(bot.target);
        }
        assert_eq!(chosen.len(), ids.len());
        let most = ids.iter().map(|id| chosen.iter().filter(|other| *other == id).count()).max();
        assert!(most.unwrap() <= 4, "{chosen:?}");
    }

    #[test]
    fn hard_outplays_easy() {
        let (wins, points) = duel(Easy, Hard, 3, 1);
        assert!(wins[1] > wins[0], "Siege {wins:?}, Punkte {points:?}");
        assert!(points[1] > points[0] * 3 / 2, "Siege {wins:?}, Punkte {points:?}");
    }

    /// Bis zu sieben Bots rechnen je Schritt beim Starter mit, 60-mal in der Sekunde.
    /// Die Schranke ist weit: Sie gilt auch ohne Optimierung und auf lahmen Rechnern.
    #[test]
    fn a_step_is_cheap() {
        let started = Instant::now();
        let total = play(&[Hard; 8], 1, 1);
        let per_step = started.elapsed() / ((total.playing + 1) * 8);
        assert!(per_step.as_micros() < 300, "{per_step:?} je Schritt");
    }

    /// Wie ein Rennen ausging.
    struct Finish {
        layout: Layout,
        ticks: u32,
        /// So viele kamen an.
        home: usize,
        ranking: Vec<PlayerId>,
        /// Ihre Autos, in derselben Reihenfolge.
        classes: Vec<CarClass>,
        wrecks: u32,
        /// Treffer von Auto zu Auto.
        hits: u32,
    }

    /// Lässt diese Stufen auf jeder Strecke ein Rennen fahren.
    fn races(levels: &[Level], seed: u64) -> Vec<Finish> {
        let mut world = World::race(seed);
        let mut bots: Vec<_> = levels
            .iter()
            .zip(seed * 100..)
            .map(|(&level, seed)| (world.spawn().unwrap(), Bot::new(level, seed)))
            .collect();
        let mut results = Vec::new();
        let (mut ticks, mut wrecks, mut hits, mut next) = (0, 0, 0, 0_u8);
        while results.len() < Layout::TRACKS.len() {
            let state = world.state();
            for (id, bot) in &mut bots {
                let body = state.car(*id).unwrap().body;
                world.apply(*id, bot.step(&state, *id, body));
            }
            let before = state.phase;
            world.advance();
            let state = world.state();
            for event in &state.events {
                // Jedes Ereignis steht in mehreren Zuständen.
                if event.number.wrapping_sub(next) >= 128 {
                    continue;
                }
                next = event.number.wrapping_add(1);
                wrecks += u32::from(matches!(event.kind, EventKind::Wrecked { .. }));
                hits += u32::from(matches!(event.kind, EventKind::Hit { .. }));
            }
            match (before, state.phase) {
                (Phase::Playing { .. }, Phase::Over { .. }) => {
                    let home = state.cars.iter().filter(|car| car.place > 0).count();
                    let (layout, ranking) = (state.layout, state.ranking());
                    let class = |&id: &PlayerId| state.car(id).unwrap().class;
                    let classes = ranking.iter().map(class).collect();
                    results.push(Finish { layout, ticks, home, ranking, classes, wrecks, hits });
                    (ticks, wrecks, hits) = (0, 0, 0);
                }
                (Phase::Playing { .. }, _) => ticks += 1,
                _ => {}
            }
        }
        results
    }

    /// Dasselbe mit so vielen Startwerten, gleichzeitig auf mehreren Kernen.
    fn many_races(levels: &[Level], seeds: u64) -> Vec<Finish> {
        std::thread::scope(|scope| {
            let runs: Vec<_> =
                (1..=seeds).map(|seed| scope.spawn(move || races(levels, seed))).collect();
            runs.into_iter().flat_map(|run| run.join().unwrap()).collect()
        })
    }

    fn assert_finishing(level: Level, seed: u64) {
        for Finish { layout, ticks, home, .. } in races(&[level; 4], seed) {
            assert!(ticks < u32::from(RACE_TICKS) - 600, "{level:?} {layout:?}: {ticks}");
            assert!(home >= 2, "{level:?} {layout:?}: {home} im Ziel");
        }
    }

    // Je Stufe ein Test, damit sie gleichzeitig laufen.
    #[test]
    fn easy_bots_finish_every_track_in_time() {
        assert_finishing(Easy, 1);
    }

    #[test]
    fn medium_bots_finish_every_track_in_time() {
        assert_finishing(Medium, 2);
    }

    #[test]
    fn hard_bots_finish_every_track_in_time() {
        assert_finishing(Hard, 3);
    }

    /// Zahlen zu den Rennen: `cargo test -p lancenter-derby --release -- --ignored --nocapture
    /// race_times`.
    #[test]
    #[ignore = "Messung, dauert"]
    fn race_times() {
        for levels in [vec![Easy; 8], vec![Medium; 8], vec![Hard; 8], vec![Hard; 1 + 1]] {
            let runs = many_races(&levels, 6);
            for layout in Layout::TRACKS {
                let runs: Vec<_> = runs.iter().filter(|run| run.layout == layout).collect();
                let mean = |of: &dyn Fn(&Finish) -> f32| {
                    runs.iter().map(|run| of(run)).sum::<f32>() / runs.len() as f32
                };
                println!(
                    "{:?} x {}: {layout:?} {:.0} s, {:.1} im Ziel, {:.0} Treffer, \
                     {:.1} Totalschäden",
                    levels[0],
                    levels.len(),
                    mean(&|run| run.ticks as f32 / TICK_RATE as f32),
                    mean(&|run| run.home as f32),
                    mean(&|run| run.hits as f32),
                    mean(&|run| run.wrecks as f32),
                );
            }
        }
        // Wer auf welchem Platz startet, soll nicht entscheiden: Die Stufen sitzen gemischt.
        let mixed = [Easy, Hard, Medium, Easy, Hard, Medium];
        let starts = (12 * Layout::TRACKS.len() * mixed.len() / Level::ALL.len()) as f32;
        let mut places = [0_usize; 3];
        for Finish { ranking, .. } in many_races(&mixed, 12) {
            for (place, id) in ranking.iter().enumerate() {
                places[mixed[usize::from(id.0)] as usize] += place + 1;
            }
        }
        println!(
            "Mittlerer Platz (leicht, mittel, schwer): {:?}",
            places.map(|sum| sum as f32 / starts)
        );
    }

    /// Ob ein Auto zu gut ist: `cargo test -p lancenter-derby --release -- --ignored --nocapture
    /// class_balance`. Bots wählen zufällig.
    #[test]
    #[ignore = "Messung, dauert"]
    fn class_balance() {
        let mut places = [(0, 0); CarClass::ALL.len()];
        let mut arrived = [0; CarClass::ALL.len()];
        for Finish { classes, home, .. } in many_races(&[Hard; 8], 12) {
            for (place, class) in classes.into_iter().enumerate() {
                let (sum, count) = &mut places[class as usize];
                (*sum, *count) = (*sum + place + 1, *count + 1);
                arrived[class as usize] += u32::from(place < home);
            }
        }
        // Siege und Teilnahmen im Derby.
        let mut wins = [(0, 0); CarClass::ALL.len()];
        for seed in 1..=12 {
            let mut world = World::new(seed);
            let mut bots: Vec<_> = (0..8)
                .map(|seat| (world.spawn().unwrap(), Bot::new(Hard, seed * 100 + seat)))
                .collect();
            let mut rounds = 0;
            while rounds < 8 {
                let state = world.state();
                for (id, bot) in &mut bots {
                    let body = state.car(*id).unwrap().body;
                    world.apply(*id, bot.step(&state, *id, body));
                }
                world.advance();
                let after = world.state();
                let (Phase::Playing { .. }, Phase::Over { winner, .. }) =
                    (state.phase, after.phase)
                else {
                    continue;
                };
                rounds += 1;
                for car in &after.cars {
                    let (won, count) = &mut wins[car.class as usize];
                    *won += u32::from(winner == Some(car.id));
                    *count += 1;
                }
            }
        }
        for class in CarClass::ALL {
            let ((sum, starts), (won, rounds)) = (places[class as usize], wins[class as usize]);
            println!(
                "{class:?}: im Rennen Platz {:.2} von 8, {:.0} % im Ziel, im Derby {:.1} % Siege",
                sum as f32 / starts as f32,
                100.0 * arrived[class as usize] as f32 / starts as f32,
                100.0 * won as f32 / rounds as f32,
            );
        }
    }

    /// Zahlen zur Tabelle der Stufen: `cargo test -p lancenter-derby --release -- --ignored
    /// --nocapture measure`.
    #[test]
    #[ignore = "Messung, dauert"]
    fn measure() {
        let (seeds, rounds) = (12, 6);
        for level in Level::ALL {
            for seats in [2, 4, 8] {
                let started = Instant::now();
                let total = series(&vec![level; seats], seeds, rounds);
                let (played, elapsed) = (total.rounds() as f32, started.elapsed());
                println!(
                    "{level:?} x {seats}: Runde {:.0} s, {:.1} Totalschäden (davon {:.1} ohne \
                     Verdienst), {:.0} Treffer, {:.0} Punkte je Runde, {} von {played} \
                     unentschieden, längster Stillstand {:.1} s, {:?} je Schritt samt Welt",
                    total.playing as f32 / played / TICK_RATE as f32,
                    total.wrecked() as f32 / played,
                    total.unearned as f32 / played,
                    total.hits.iter().sum::<u32>() as f32 / played,
                    total.points.iter().sum::<u32>() as f32 / played,
                    total.draws,
                    total.idle as f32 / TICK_RATE as f32,
                    elapsed / (total.playing * seats as u32),
                );
            }
        }
        for (low, high) in [(Easy, Medium), (Medium, Hard), (Easy, Hard)] {
            let (wins, points) = duel(low, high, 2 * seeds, rounds);
            println!("{low:?} gegen {high:?}: Siege {wins:?}, Punkte {points:?}");
        }
    }
}
