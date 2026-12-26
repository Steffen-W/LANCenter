//! Werte und Verhalten der Maschinen.

use super::{World, is_boss_wave, strikes::NOTICE_TICKS, weapons::Blast};
use crate::{
    Enemy, EnemyKind, GRID_HEIGHT, GRID_WIDTH, MAX_SPARKS, PLAYER_SIZE, PlayerId, Position,
    PropKind, Spark, TICK_RATE, TICK_SECONDS, Tile,
    field::{ray, slide},
};

/// Abstand zwischen zwei Schlägen einer Maschine (0,75 s).
const STRIKE_TICKS: u8 = 45;
/// So weit reicht ein Schlag über den eigenen Körper hinaus.
const STRIKE_REACH: f32 = 0.15;
/// Näher als das geht es bei freier Sicht geradewegs auf den Spieler zu.
const CHARGE_DISTANCE: f32 = 2.5;

/// Schredder: Pause zwischen zwei Angriffen (4 s) und Abstand, unter dem er stampft statt
/// zu schleudern.
const ATTACK_TICKS: u8 = 240;
const STOMP_RANGE: f32 = 3.0;

/// Schweißer: Reichweite, Pause zwischen zwei Würfen (2,5 s), Tempo und Lebensdauer (4 s)
/// ihrer Funkenkugeln.
const THROW_RANGE: f32 = 8.0;
const THROW_TICKS: u8 = 150;
const BALL_SPEED: f32 = 3.0;
const BALL_TICKS: u16 = 4 * TICK_RATE as u16;
const BALL_RADIUS: f32 = 0.15;
const BALL_DAMAGE: u8 = 25;

struct Stats {
    health: f32,
    /// Kacheln pro Sekunde.
    speed: f32,
    /// Schaden an Spielern und an Hingestelltem.
    damage: u8,
    demolition: u16,
    radius: f32,
    /// Punkte vor dem Multiplikator.
    worth: u32,
}

fn stats(kind: EnemyKind) -> Stats {
    let (health, speed, damage, demolition, radius, worth) = match kind {
        EnemyKind::Collector => (30.0, 1.9, 10, 20, 0.35, 10),
        EnemyKind::Runner => (20.0, 3.4, 8, 10, 0.3, 15),
        EnemyKind::Welder => (150.0, 1.5, 10, 30, 0.4, 40),
        EnemyKind::Press => (400.0, 1.1, 30, 200, 0.5, 100),
        EnemyKind::Shredder => (1000.0, 1.2, 30, 400, 0.8, 500),
    };
    Stats { health, speed, damage, demolition, radius, worth }
}

/// Arten nach Stärke, die stärkste zuerst: ab welcher Welle sie erscheinen und welcher
/// Anteil der Maschinen in Prozent dann zu ihnen gehört. Den Rest stellen die Sammler.
const SPECIALS: [(EnemyKind, u16, u32); 3] =
    [(EnemyKind::Press, 6, 6), (EnemyKind::Welder, 4, 12), (EnemyKind::Runner, 2, 18)];

/// Art der nächsten Maschine; `roll` ist eine Zufallszahl unter 100. Die Vorhut ist von
/// der stärksten Art, damit jede sicher auftritt, in jeder fünften Welle ein Schredder.
pub(super) fn kind_for(wave: u16, vanguard: bool, roll: u32) -> EnemyKind {
    if vanguard && is_boss_wave(wave) {
        return EnemyKind::Shredder;
    }
    let mut rest = roll;
    for (kind, _, share) in SPECIALS.into_iter().filter(|&(_, first, _)| wave >= first) {
        if vanguard || rest < share {
            return kind;
        }
        rest -= share;
    }
    EnemyKind::Collector
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Machine {
    pub id: u8,
    pub kind: EnemyKind,
    pub health: f32,
    full_health: f32,
    pub position: Position,
    strike: u8,
    /// Schritte bis zum nächsten Angriff aus der Ferne.
    attack: u8,
}

impl Machine {
    /// `toughness` ist ein Faktor auf das Leben ihrer Art.
    pub(super) fn new(id: u8, kind: EnemyKind, position: Position, toughness: f32) -> Self {
        let health = stats(kind).health * toughness;
        let attack = THROW_TICKS / 2;
        Self { id, kind, health, full_health: health, position, strike: 0, attack }
    }

    pub(super) fn state(&self) -> Enemy {
        Enemy::new(self.id, self.kind, self.health / self.full_health, self.position)
    }

    pub(super) fn radius(&self) -> f32 {
        stats(self.kind).radius
    }

    pub(super) fn worth(&self) -> u32 {
        stats(self.kind).worth
    }
}

/// Funkenkugel im Flug.
#[derive(Debug, Clone, Copy)]
pub(super) struct Ball {
    id: u8,
    pub position: Position,
    velocity: (f32, f32),
    ticks: u16,
}

impl Ball {
    pub(super) fn state(&self) -> Spark {
        Spark::new(self.id, self.position)
    }
}

/// Was eine Maschine in einem Schritt anrichtet. Gesammelt ausgeführt, damit sich
/// während des Durchlaufs nichts an den Maschinen ändert.
enum Deed {
    Hit(PlayerId, u8),
    Demolish(Tile, u16),
    Throw(Position, Position),
    HurlScrap,
    Stomp(Position),
}

impl World {
    pub(super) fn move_machines(&mut self) {
        let targets: Vec<_> = self.alive().map(|player| (player.id, player.position)).collect();
        if targets.is_empty() || self.machines.is_empty() {
            return;
        }
        let sources = targets.iter().map(|&(_, position)| Tile::containing(position)).collect();
        self.flow.update(sources, &self.obstacles);
        let pushes = self.pushes();
        let mut deeds = Vec::new();
        let mut machines = std::mem::take(&mut self.machines);
        for (machine, push) in machines.iter_mut().zip(pushes) {
            self.act(machine, push, &targets, &mut deeds);
        }
        self.machines = machines;
        for deed in deeds {
            match deed {
                Deed::Hit(id, damage) => {
                    if let Some(player) = self.players.get_mut(&id) {
                        player.hurt(damage);
                    }
                }
                Deed::Demolish(tile, damage) => self.demolish(tile, damage),
                Deed::Throw(from, to) => self.throw(from, to),
                Deed::HurlScrap => self.hurl_scrap(),
                Deed::Stomp(at) => self.stomp(at),
            }
        }
        self.sweep();
    }

    fn act(
        &self,
        machine: &mut Machine,
        push: (f32, f32),
        targets: &[(PlayerId, Position)],
        deeds: &mut Vec<Deed>,
    ) {
        let stats = stats(machine.kind);
        machine.strike = machine.strike.saturating_sub(1);
        machine.attack = machine.attack.saturating_sub(1);
        let here = machine.position;
        let nearest = targets
            .iter()
            .map(|&(id, position)| (id, position, here.distance(position)))
            .min_by(|a, b| a.2.total_cmp(&b.2));
        let Some((id, target, distance)) = nearest else { return };
        let sees = |range: f32| {
            let angle = (target.y - here.y).atan2(target.x - here.x);
            distance < range && ray(here, angle, distance, &self.obstacles) >= distance
        };

        if machine.attack == 0 {
            match machine.kind {
                EnemyKind::Welder if sees(THROW_RANGE) => {
                    machine.attack = THROW_TICKS;
                    deeds.push(Deed::Throw(here, target));
                }
                EnemyKind::Shredder => {
                    machine.attack = ATTACK_TICKS;
                    let near = distance < STOMP_RANGE;
                    deeds.push(if near { Deed::Stomp(here) } else { Deed::HurlScrap });
                }
                _ => {}
            }
        }
        // Bis zum Einschlag steht er still, sonst läge die Markierung nicht mehr um ihn.
        let bracing =
            machine.kind == EnemyKind::Shredder && machine.attack > ATTACK_TICKS - NOTICE_TICKS;
        let touch = PLAYER_SIZE / 2.0 + stats.radius + STRIKE_REACH;
        let touching = distance < touch;
        if touching && machine.strike == 0 {
            machine.strike = STRIKE_TICKS;
            deeds.push(Deed::Hit(id, stats.damage));
        }

        let next = self.flow.next(Tile::containing(here));
        let stride = stats.speed * TICK_SECONDS;
        let towards = |goal: Position| {
            let (dx, dy) = (goal.x - here.x, goal.y - here.y);
            let share = stride / dx.hypot(dy).max(stride);
            slide(here, dx * share + push.0, dy * share + push.1, &self.obstacles)
        };
        let charge = towards(target);
        // Auch bei freier Sicht kann der breite Körper an einer Ecke hängen bleiben.
        let charging = sees(CHARGE_DISTANCE) && charge.distance(target) < distance - stride / 4.0;
        machine.position = match next {
            // Wer dicht dran ist, bleibt stehen statt in den Spieler hineinzulaufen.
            _ if touching || bracing => towards(here),
            Some(next) if !charging => towards(next.center()),
            _ => charge,
        };

        // Steht etwas Hingestelltes im Weg, wird es zerlegt.
        if let Some(next) = next.filter(|&next| !touching && self.obstacles.contains(next))
            && machine.strike == 0
        {
            let (center, reach) = (next.center(), 0.5 + PLAYER_SIZE / 2.0 + 0.1);
            let at = machine.position;
            if (at.x - center.x).abs() < reach && (at.y - center.y).abs() < reach {
                machine.strike = STRIKE_TICKS;
                deeds.push(Deed::Demolish(next, stats.demolition));
            }
        }
    }

    /// Wie stark jede Maschine von ihren Nachbarn weggeschoben wird.
    fn pushes(&self) -> Vec<(f32, f32)> {
        /// Größte Verschiebung je Schritt; sanfter als das langsamste Tempo.
        const STRENGTH: f32 = 0.012;
        let push = |(index, machine): (usize, &Machine)| {
            let (mut x, mut y) = (0.0, 0.0);
            for (other, neighbour) in self.machines.iter().enumerate() {
                let wanted = machine.radius() + neighbour.radius();
                let distance = machine.position.distance(neighbour.position);
                if other == index || distance >= wanted {
                    continue;
                }
                let strength = STRENGTH * (1.0 - distance / wanted);
                if distance > 1e-3 {
                    x += (machine.position.x - neighbour.position.x) / distance * strength;
                    y += (machine.position.y - neighbour.position.y) / distance * strength;
                } else {
                    // Genau aufeinander: jede in eine andere Richtung.
                    let side = if index < other { 1.0 } else { -1.0 };
                    x += side * strength;
                    y += side * strength * 0.5;
                }
            }
            (x.clamp(-STRENGTH, STRENGTH), y.clamp(-STRENGTH, STRENGTH))
        };
        self.machines.iter().enumerate().map(push).collect()
    }

    fn throw(&mut self, from: Position, to: Position) {
        if self.balls.len() >= MAX_SPARKS {
            return;
        }
        let distance = from.distance(to).max(0.01);
        let speed = BALL_SPEED * TICK_SECONDS / distance;
        let velocity = ((to.x - from.x) * speed, (to.y - from.y) * speed);
        self.next_ball = self.next_ball.wrapping_add(1);
        self.balls.push(Ball { id: self.next_ball, position: from, velocity, ticks: BALL_TICKS });
    }

    /// Funkenkugeln fliegen geradeaus, bis sie einen Spieler oder ein Hindernis treffen.
    pub(super) fn move_balls(&mut self) {
        let mut balls = std::mem::take(&mut self.balls);
        balls.retain_mut(|ball| {
            ball.ticks = ball.ticks.saturating_sub(1);
            ball.position.x += ball.velocity.0;
            ball.position.y += ball.velocity.1;
            let at = ball.position;
            let inside = at.x > 0.0
                && at.y > 0.0
                && at.x < f32::from(GRID_WIDTH)
                && at.y < f32::from(GRID_HEIGHT);
            if ball.ticks == 0 || !inside || self.obstacles.contains(Tile::containing(at)) {
                return false;
            }
            let hit = self.players.values_mut().find(|player| {
                player.state.alive()
                    && player.state.position.distance(at) < PLAYER_SIZE / 2.0 + BALL_RADIUS
            });
            if let Some(player) = hit {
                player.hurt(BALL_DAMAGE);
                return false;
            }
            true
        });
        self.balls = balls;
    }

    /// Minen gehen hoch, sobald eine Maschine darauf tritt.
    pub(super) fn trip_mines(&mut self) {
        while let Some(index) = self.items.iter().position(|item| {
            item.kind == PropKind::Mine
                && self.machines.iter().any(|machine| {
                    machine.position.distance(item.tile.center()) < 0.3 + machine.radius()
                })
        }) {
            let mine = self.items.swap_remove(index);
            self.explode(Blast::mine(mine.tile.center()), mine.owner);
            self.sweep();
        }
    }
}
