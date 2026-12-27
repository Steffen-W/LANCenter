//! Computergegner der Arena.
//!
//! Ein Bot sieht denselben Zustand wie jeder Mitspieler und liefert je Schritt eine
//! Eingabe. Er kennt weder Uhr noch Netz: Derselbe Startwert und dieselben Zustände
//! ergeben dieselben Eingaben.
//!
//! Die Figur läuft von Kachelmitte zu Kachelmitte. Entschieden wird nur, wenn sie
//! ankommt oder sich Bomben und Flammen ändern; dazwischen hält sie Kurs. Jede
//! Entscheidung beruht auf zwei Tabellen: wann welche Kachel brennt ([`Danger`]) und
//! wann die Figur frühestens wo sein kann, ohne dass Flammen sie einholen ([`Paths`]).

use std::{cmp::Reverse, collections::VecDeque};

use lancenter_realtime::{Level, Rng};

use crate::{
    Bomb, FLAME_TICKS, FUSE_TICKS, Input, PLAYER_SIZE, Phase, PlayerId, PlayerState, Position,
    State, TICK_SECONDS, Tile, TileKind, TileSet, blast,
};

/// Worin sich die Stufen unterscheiden. Der Ablauf ist für alle derselbe.
#[derive(Debug, Clone, Copy)]
struct Tuning {
    /// So viele Schritte vergehen, bis der Bot auf neue Bomben und Flammen reagiert.
    reaction: u8,
    /// Er bemerkt eine fremde Bombe erst, wenn ihre Zündschnur höchstens so lang ist.
    foresight: u8,
    /// Ob er vorhersieht, dass Bomben einander früher zünden.
    chains: bool,
    /// Ob er Bomben auch legt, um jemandem den letzten Ausweg zu nehmen.
    traps: bool,
    /// Ob er nur Bomben legt, deren Fluchtweg ihm kein Gegner mit einer eigenen
    /// versperren kann.
    wary: bool,
    /// Umweg in Kacheln, den ihm ein Gegner in Reichweite wert ist; negativ heißt,
    /// dass er lieber Kisten sprengt.
    hunt: i8,
    /// Umweg in Kacheln, den ihm ein Extra wert ist.
    appetite: i8,
}

impl Tuning {
    const fn of(level: Level) -> Self {
        match level {
            Level::Easy => Tuning {
                reaction: 20,
                foresight: 70,
                chains: false,
                traps: false,
                wary: false,
                hunt: -6,
                appetite: 1,
            },
            Level::Medium => Tuning {
                reaction: 8,
                foresight: 110,
                chains: false,
                traps: false,
                wary: false,
                hunt: 0,
                appetite: 4,
            },
            Level::Hard => Tuning {
                reaction: 0,
                foresight: u8::MAX,
                chains: true,
                traps: true,
                wary: true,
                hunt: 6,
                appetite: 8,
            },
        }
    }
}

/// Näher als das an der Mitte einer Kachel gilt sie als erreicht.
const ARRIVED: f32 = 0.02;
/// Weiter als das vom Ziel entfernt wurde die Figur versetzt, etwa an den Start.
const STRAYED: f32 = 1.6;
/// Sicherheitsabstand zu Flammen in Schritten, vor ihnen wie nach ihnen. Auf der Flucht
/// knapp; großzügig, bevor die eigene Bombe fällt, denn danach läuft nie alles nach Plan.
const TIGHT: u16 = 3;
const AMPLE: u16 = 10;
/// Wer stehen bleibt, überlegt nach so vielen Schritten neu.
const PATIENCE: u8 = 6;
/// Zeitpunkt für alles, was nicht eintritt.
const NEVER: u16 = u16::MAX;

/// Steuert eine Figur.
#[derive(Debug)]
pub struct Bot {
    tuning: Tuning,
    rng: Rng,
    /// Eigene Vorlieben unter fast gleich guten Zielen. Ohne sie liefen Bots, die
    /// einmal auf derselben Kachel stehen, für immer im Gleichschritt.
    taste: u32,
    /// Kachel, zu deren Mitte die Figur läuft.
    target: Option<Tile>,
    /// Schritte bis zur nächsten Entscheidung; `None` heißt bei der Ankunft.
    wait: Option<u8>,
    /// Bomben und Flammen, wie der Bot sie zuletzt gesehen hat.
    seen: (TileSet, TileSet),
    /// Runde, die er zuletzt gesehen hat.
    round: Option<u16>,
}

impl Bot {
    /// Derselbe Startwert ergibt bei gleichem Verlauf dieselben Eingaben.
    pub fn new(level: Level, seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        Self {
            tuning: Tuning::of(level),
            taste: rng.draw(),
            rng,
            target: None,
            wait: Some(0),
            seen: (TileSet::EMPTY, TileSet::EMPTY),
            round: None,
        }
    }

    /// Eingabe für den nächsten Schritt. `position` ist die eigene, bei Mitspielern
    /// über das Netz die vorhergesagte.
    pub fn step(&mut self, state: &State, me: PlayerId, position: Position) -> Input {
        let waiting = state.phase == Phase::Waiting;
        // Erst ab dem zweiten Schritt, siehe `World::apply`.
        let ready = waiting && self.round == Some(state.round);
        self.round = Some(state.round);
        let Some(me) = state.player(me).filter(|me| me.alive && !waiting) else {
            (self.target, self.wait) = (None, Some(0));
            return Input::default().with_ready(ready);
        };
        let seen = (state.obstacles().bombs, state.flames);
        if seen != self.seen {
            self.seen = seen;
            let reaction = self.tuning.reaction;
            self.wait = Some(self.wait.map_or(reaction, |wait| wait.min(reaction)));
        }
        let underway = self
            .target
            .is_some_and(|target| (ARRIVED..STRAYED).contains(&distance(position, target)));
        let decide = match self.wait {
            None => !underway,
            Some(0) => true,
            Some(wait) => {
                self.wait = Some(wait - 1);
                false
            }
        };
        let here = Tile::containing(position);
        let mut bomb = false;
        if decide {
            let target;
            (target, bomb) = self.plan(state, me, position);
            self.target = Some(target);
            let stay = target == here && distance(position, here) < ARRIVED;
            self.wait = stay.then_some(PATIENCE);
        }
        if bomb {
            // Stehen bleiben, damit die Bombe genau auf der Kachel landet, für die der
            // Fluchtweg gilt.
            return Input::default().with_bomb(true);
        }
        steer(position, self.target.unwrap_or(here).center(), me.speed())
    }

    /// Wohin als Nächstes und ob vorher eine Bombe fällt.
    fn plan(&mut self, state: &State, me: &PlayerState, position: Position) -> (Tile, bool) {
        let Tuning { foresight, chains, traps, wary, hunt, appetite, .. } = self.tuning;
        let taste = self.taste;
        let here = Tile::containing(position);
        let walker = (position, me.speed());
        let bombs = state.obstacles().bombs;
        let noticed = |bomb: &&Bomb| bomb.owner == me.id || bomb.fuse <= foresight;
        let danger = Danger::new(state, state.bombs.iter().filter(noticed), chains);
        if danger.threatens(here) {
            // Notfalls ohne jeden Abstand.
            let flee = |margin| {
                Paths::new(state, &danger, &bombs, walker, Some(margin)).refuge(&danger, taste)
            };
            return (flee(TIGHT).or_else(|| flee(0)).unwrap_or(here), false);
        }

        // Wer auf derselben Kachel steht, entkäme jeder Bombe so gut wie man selbst.
        let rivals: TileSet = rivals_of(state, me)
            .map(|rival| Tile::containing(rival.position))
            .filter(|&tile| tile != here)
            .collect();
        // Kisten, die nicht ohnehin gleich brennen.
        let crates: TileSet = state.blocks.iter().filter(|&tile| !danger.threatens(tile)).collect();
        let lying = state.bombs.iter().filter(|bomb| bomb.owner == me.id).count();
        let loaded = lying < usize::from(me.bombs) && !bombs.contains(here);
        if loaded {
            let fresh = |player: &PlayerState| Bomb {
                tile: Tile::containing(player.position),
                fuse: FUSE_TICKS,
                range: player.range,
                owner: player.id,
            };
            // Vor der eigenen Bombe schaut jeder genau hin, auch wer sonst spät aufmerkt.
            // Die eigene landet dort, wo die Figur wirklich steht: Der Zustand kann über
            // das Netz ein wenig nachhängen.
            let mine = Bomb { tile: here, ..fresh(me) };
            let after = Danger::new(state, state.bombs.iter().chain([&mine]), chains);
            let escape = if wary {
                // Als legte jeder Gegner im selben Moment eine Bombe, wo er steht.
                let worst: Vec<_> =
                    std::iter::once(mine).chain(rivals_of(state, me).map(fresh)).collect();
                let blocked = bombs.iter().chain(rivals.iter()).collect();
                let danger = Danger::new(state, state.bombs.iter().chain(&worst), chains);
                Paths::new(state, &danger, &blocked, walker, Some(AMPLE)).refuge(&danger, taste)
            } else {
                Paths::new(state, &after, &bombs, walker, Some(AMPLE)).refuge(&after, taste)
            };
            let reach = blast(here, me.range, &state.blocks);
            let worthwhile = || {
                reach.intersects(&crates)
                    || reach.intersects(&rivals)
                    || traps && rivals_trapped(state, me, here, &after)
            };
            if let Some(next) = escape.filter(|_| worthwhile()) {
                return (next, true);
            }
        }

        // Sonst zum lohnendsten Ziel, ohne bedrohte Kacheln zu betreten.
        let paths = Paths::new(state, &danger, &bombs, walker, None);
        let pace = pace(me.speed());
        // Gejagt wird aus der Entfernung: Dicht an dicht hätte keiner etwas davon.
        let crowded: TileSet =
            rivals.iter().flat_map(|tile| neighbours(tile).chain([tile])).collect();
        let goal = paths.best(taste, |tile, arrival| {
            // Hier lohnt keine Bombe, oder es gäbe kein Entkommen.
            if loaded && tile == here {
                return None;
            }
            let reach = blast(tile, me.range, &state.blocks);
            let detour = if state.extras.iter().any(|extra| extra.tile == tile) {
                appetite
            } else if reach.intersects(&crates) {
                0
            } else if reach.intersects(&rivals) && !crowded.contains(tile) {
                hunt
            } else {
                return None;
            };
            let whim = i32::from(whim(tile, taste) % pace);
            Some(i32::from(arrival) - i32::from(detour) * i32::from(pace) + whim)
        });
        let stroll = || {
            // Nichts zu tun: ein wenig herumlaufen statt wie angewurzelt zu stehen.
            let near = || neighbours(here).filter(|&tile| paths.reaches(tile));
            near().nth(self.rng.draw() as usize % near().count().max(1))
        };
        (goal.or_else(stroll).unwrap_or(here), false)
    }
}

fn rivals_of<'a>(state: &'a State, me: &PlayerState) -> impl Iterator<Item = &'a PlayerState> {
    let me = me.id;
    state.players.iter().filter(move |player| player.alive && player.id != me)
}

/// Ob einem Gegner nach der geplanten Bombe kein Ausweg bleibt.
fn rivals_trapped(state: &State, me: &PlayerState, here: Tile, after: &Danger) -> bool {
    let mut bombs = state.obstacles().bombs;
    bombs.insert(here);
    rivals_of(state, me).filter(|rival| after.threatens(Tile::containing(rival.position))).any(
        |rival| {
            let walker = (rival.position, rival.speed());
            Paths::new(state, after, &bombs, walker, Some(0)).refuge(after, 0).is_none()
        },
    )
}

fn neighbours(tile: Tile) -> impl Iterator<Item = Tile> + Clone {
    [(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().filter_map(move |(dx, dy)| tile.offset(dx, dy))
}

/// Weg zur Mitte der Kachel, wenn die Figur nacheinander entlang beider Achsen läuft.
fn distance(from: Position, to: Tile) -> f32 {
    let to = to.center();
    (to.x - from.x).abs() + (to.y - from.y).abs()
}

/// Zufällig wirkende Zahl je Kachel, für jeden `taste` eine andere Verteilung.
fn whim(tile: Tile, taste: u32) -> u16 {
    ((tile.index() as u32 ^ taste).wrapping_mul(0x9E37_79B1) >> 16) as u16
}

/// Ob die Figur in die Kachel ragt oder an ihr anliegt.
fn touches(position: Position, tile: Tile) -> bool {
    let (center, reach) = (tile.center(), 0.5 + PLAYER_SIZE / 2.0);
    (position.x - center.x).abs() < reach && (position.y - center.y).abs() < reach
}

/// Schritte, die eine Figur für eine Kachel braucht.
fn pace(speed: f32) -> u16 {
    (1.0 / (speed * TICK_SECONDS)).ceil() as u16
}

/// Eingabe, die die Figur zum Ziel bringt und genau dort anhält.
fn steer(position: Position, goal: Position, speed: f32) -> Input {
    let (mut x, mut y) = (goal.x - position.x, goal.y - position.y);
    // Erst auf die Mittellinie des Gangs, dann ihn entlang: Schräg bliebe die Figur an
    // den Ecken hängen und käme später an als geplant.
    if x.abs().min(y.abs()) > ARRIVED {
        if x.abs() < y.abs() {
            y = 0.0;
        } else {
            x = 0.0;
        }
    }
    let step = speed * TICK_SECONDS;
    Input::towards(x / step, y / step)
}

/// Ein Wert je Kachel.
struct Grid<T> {
    cells: [T; Tile::COUNT],
    /// Wert für Kacheln außerhalb, die es nicht gibt.
    empty: T,
}

impl<T: Copy> Grid<T> {
    fn new(value: T) -> Self {
        Self { cells: [value; Tile::COUNT], empty: value }
    }

    fn get(&self, tile: Tile) -> T {
        self.cells.get(tile.index()).copied().unwrap_or(self.empty)
    }

    fn set(&mut self, tile: Tile, value: T) {
        if let Some(cell) = self.cells.get_mut(tile.index()) {
            *cell = value;
        }
    }
}

/// Länge eines Zeitabschnitts in Schritten. 64 davon reichen über die längste
/// Zündschnur und ihre Flammen hinaus.
const SLOT: u16 = 5;
const HORIZON: u16 = 64 * SLOT;

/// Die Zeitabschnitte von `from` bis `until` als Bits. Was jenseits von [`HORIZON`]
/// liegt, fehlt.
fn span(from: u16, until: u16) -> u64 {
    let (first, last) = (from / SLOT, (until / SLOT).min(63));
    if first > last {
        return 0;
    }
    (u64::MAX << first) & (u64::MAX >> (63 - last))
}

/// Wann welche Kachel brennt: je Kachel ein Bit für jeden Zeitabschnitt ab jetzt.
struct Danger(Grid<u64>);

impl Danger {
    /// `bombs` sind die Bomben, mit denen zu rechnen ist, auch solche, die es noch
    /// nicht gibt.
    fn new<'a>(state: &State, bombs: impl Iterator<Item = &'a Bomb>, chains: bool) -> Self {
        let mut danger = Self(Grid::new(0));
        // Wie lange Flammen schon brennen, verrät der Zustand nicht.
        state.flames.iter().for_each(|tile| danger.burn(tile, 0));
        let mut bombs: Vec<_> = bombs.copied().collect();
        let mut blocks = state.blocks;
        loop {
            // In der Reihenfolge, in der sie hochgehen. Hinter einer gesprengten Kiste
            // reicht die nächste Explosion weiter.
            bombs.sort_by_key(|bomb| Reverse(bomb.fuse));
            let Some(bomb) = bombs.pop() else { break };
            let reach = blast(bomb.tile, bomb.range, &blocks);
            for tile in reach.iter() {
                danger.burn(tile, bomb.fuse);
                blocks.remove(tile);
            }
            if chains {
                let caught = bombs.iter_mut().filter(|other| reach.contains(other.tile));
                caught.for_each(|other| other.fuse = bomb.fuse);
            }
        }
        danger
    }

    fn burn(&mut self, tile: Tile, at: u8) {
        let at = u16::from(at);
        self.0.set(tile, self.0.get(tile) | span(at, at + u16::from(FLAME_TICKS)));
    }

    /// Ob die Kachel irgendwann brennt.
    fn threatens(&self, tile: Tile) -> bool {
        self.0.get(tile) != 0
    }

    /// Ob die Kachel in der ganzen Zeitspanne nicht brennt.
    fn spares(&self, tile: Tile, from: u16, until: u16) -> bool {
        self.0.get(tile) & span(from, until) == 0
    }
}

/// Wohin eine Figur laufen kann, ohne in Flammen zu geraten.
struct Paths {
    /// Schritte bis zur Mitte der Kachel; [`NEVER`] für unerreichbare.
    arrival: Grid<u16>,
    /// Erste Kachel des Wegs dorthin.
    first: Grid<Tile>,
    /// So lange vor und nach der Ankunft in der Mitte steht die Figur auf einer Kachel.
    stay: u16,
}

impl Paths {
    /// Breitensuche von der Stelle des Läufers aus, der mit `speed` läuft. Mit
    /// `margin` genügt es, um so viele Schritte vor den Flammen wieder weg zu sein oder
    /// nach ihnen zu kommen. Ohne betritt er nur Kacheln, die nie brennen.
    fn new(
        state: &State,
        danger: &Danger,
        bombs: &TileSet,
        (position, speed): (Position, f32),
        margin: Option<u16>,
    ) -> Self {
        let start = Tile::containing(position);
        let per_tile = pace(speed);
        let (calm, margin) = (margin.is_none(), margin.unwrap_or(0));
        let stay = per_tile / 2 + margin;
        // Ein Hauch daneben ist noch kein zusätzlicher Schritt.
        let ticks_to =
            |tile| (distance(position, tile) / (speed * TICK_SECONDS) - 0.1).ceil() as u16;
        let mut paths = Self { arrival: Grid::new(NEVER), first: Grid::new(start), stay };
        paths.arrival.set(start, ticks_to(start));
        let mut queue = VecDeque::from([start]);
        while let Some(tile) = queue.pop_front() {
            // Auf der eigenen Kachel steht die Figur schon, auch auf einer Bombe.
            let (at, since) = match paths.arrival.get(tile) {
                _ if tile == start => (0, 0),
                at => (at, at.saturating_sub(stay)),
            };
            for next in neighbours(tile) {
                // Eine Bombe hält nur auf, wer sie nicht schon berührt, und nur bis sie
                // explodiert ist. Bleibt sie unbemerkt, ist das nicht abzusehen.
                let bomb = bombs.contains(next) && !(tile == start && touches(position, next));
                let closed = state.tile(next) != TileKind::Floor
                    || danger.threatens(next) && calm
                    || !danger.threatens(next) && bomb;
                if closed || next == start || paths.reaches(next) {
                    continue;
                }
                let direct = at + if tile == start { ticks_to(next) } else { per_tile };
                // Sofort los oder warten, solange es hier nicht brennt, bis es dort
                // lange genug nicht brennt.
                let left = |arrival: u16| (arrival + margin).saturating_sub(per_tile / 2);
                let arrival = (direct..direct + HORIZON)
                    .step_by(usize::from(SLOT))
                    .take_while(|&arrival| danger.spares(tile, since, left(arrival)))
                    .find(|&arrival| {
                        let until = if bomb { NEVER } else { arrival + stay };
                        danger.spares(next, arrival.saturating_sub(stay), until)
                    });
                let Some(arrival) = arrival else { continue };
                paths.arrival.set(next, arrival);
                // Wer erst warten muss, bleibt vorerst, wo er ist.
                let first = match tile == start {
                    true if arrival == direct => next,
                    true => start,
                    false => paths.first.get(tile),
                };
                paths.first.set(next, first);
                queue.push_back(next);
            }
        }
        paths
    }

    fn reaches(&self, tile: Tile) -> bool {
        self.arrival.get(tile) != NEVER
    }

    /// Erste Kachel des Wegs zur erreichbaren Kachel mit der kleinsten Wertung. Die
    /// Wertung bekommt die Kachel und die Schritte bis dorthin.
    fn best<K: Ord>(&self, taste: u32, rate: impl Fn(Tile, u16) -> Option<K>) -> Option<Tile> {
        Tile::all()
            .filter(|&tile| self.reaches(tile))
            .filter_map(|tile| Some((rate(tile, self.arrival.get(tile))?, whim(tile, taste), tile)))
            .min()
            .map(|(.., tile)| self.first.get(tile))
    }

    /// Erste Kachel des Wegs zur nächsten, auf der die Figur bleiben kann: Dort brennt
    /// es nie oder bei ihrer Ankunft nicht mehr.
    fn refuge(&self, danger: &Danger, taste: u32) -> Option<Tile> {
        self.best(taste, |tile, arrival| {
            danger.spares(tile, arrival.saturating_sub(self.stay), NEVER).then_some(arrival)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Phase, World};
    use Level::{Easy, Hard, Medium};
    use lancenter_realtime::World as _;
    use std::time::Instant;

    /// Was in einem Spiel unter Bots geschehen ist, je Platz in der Reihenfolge der Stufen.
    #[derive(Debug, Default, PartialEq)]
    struct Tally {
        wins: Vec<u32>,
        draws: u32,
        deaths: Vec<u32>,
        /// Tode in der eigenen Bombe, die von selbst hochging.
        own: Vec<u32>,
        bombs: Vec<u32>,
        /// Längste Zeit, die eine lebende Figur auf derselben Kachel stand.
        idle: u32,
        scores: Vec<u32>,
    }

    impl Tally {
        fn new(seats: usize) -> Self {
            let per_seat = || vec![0; seats];
            Self {
                wins: per_seat(),
                deaths: per_seat(),
                own: per_seat(),
                bombs: per_seat(),
                scores: per_seat(),
                ..Self::default()
            }
        }

        fn add(&mut self, other: &Self) {
            let add = |a: &mut Vec<u32>, b: &[u32]| a.iter_mut().zip(b).for_each(|(a, b)| *a += b);
            add(&mut self.wins, &other.wins);
            add(&mut self.deaths, &other.deaths);
            add(&mut self.own, &other.own);
            add(&mut self.bombs, &other.bombs);
            add(&mut self.scores, &other.scores);
            self.draws += other.draws;
            self.idle = self.idle.max(other.idle);
        }

        fn rounds(&self) -> u32 {
            self.wins.iter().sum::<u32>() + self.draws
        }
    }

    /// Lässt Bots dieser Stufen so viele Schritte gegeneinander spielen.
    fn play(levels: &[Level], seed: u64, ticks: u32) -> Tally {
        let mut world = World::new(seed);
        let mut bots: Vec<_> = (0..)
            .zip(levels)
            .map(|(seat, &level)| (world.spawn().unwrap(), Bot::new(level, seed * 31 + seat)))
            .collect();
        let mut tally = Tally::new(levels.len());
        let mut still = vec![(Tile::all().next().unwrap(), 0); levels.len()];
        let mut state = world.state();
        for _ in 0..ticks {
            for (id, bot) in &mut bots {
                let position = state.player(*id).unwrap().position;
                world.apply(*id, bot.step(&state, *id, position));
            }
            let moved = world.state();
            world.advance();
            let next = world.state();
            for (seat, (id, _)) in bots.iter().enumerate() {
                let (before, after) = (moved.player(*id).unwrap(), next.player(*id).unwrap());
                let tile = Tile::containing(after.position);
                let lying = |state: &State| state.bombs.iter().filter(|b| b.owner == *id).count();
                tally.bombs[seat] += u32::from(lying(&moved) > lying(&state));
                if before.alive && !after.alive && next.round == moved.round {
                    tally.deaths[seat] += 1;
                    let own = moved.bombs.iter().any(|bomb| {
                        bomb.owner == *id
                            && bomb.fuse <= 1
                            && blast(bomb.tile, bomb.range, &moved.blocks).contains(tile)
                    });
                    tally.own[seat] += u32::from(own);
                }
                let (last, since) = &mut still[seat];
                if after.alive && tile == *last && matches!(next.phase, Phase::Playing { .. }) {
                    *since += 1;
                    tally.idle = tally.idle.max(*since);
                } else {
                    (*last, *since) = (tile, 0);
                }
            }
            if let (Phase::Playing { .. }, Phase::Over { winner, .. }) = (moved.phase, next.phase) {
                match winner {
                    Some(winner) => tally.wins[usize::from(winner.0)] += 1,
                    None => tally.draws += 1,
                }
            }
            state = next;
        }
        tally.scores = state.players.iter().map(|player| u32::from(player.score)).collect();
        tally
    }

    /// Summe über mehrere Spiele mit verschiedenen Startwerten.
    fn series(levels: &[Level], seeds: u64, ticks: u32) -> Tally {
        let mut total = Tally::new(levels.len());
        (0..seeds).for_each(|seed| total.add(&play(levels, seed, ticks)));
        total
    }

    /// Zwei gegen zwei, jede Stufe einmal auf jedem Platz: Siege und Tode der ersten
    /// und der zweiten Stufe.
    fn duel(low: Level, high: Level, seeds: u64, ticks: u32) -> ([u32; 2], [u32; 2]) {
        let there = series(&[low, high, low, high], seeds, ticks);
        let back = series(&[high, low, high, low], seeds, ticks);
        let both = |there: &[u32], back: &[u32]| {
            [there[0] + there[2] + back[1] + back[3], there[1] + there[3] + back[0] + back[2]]
        };
        (both(&there.wins, &back.wins), both(&there.deaths, &back.deaths))
    }

    #[test]
    fn the_same_seed_plays_the_same_game() {
        let levels = [Easy, Medium, Hard, Hard];
        assert_eq!(play(&levels, 7, 4_000), play(&levels, 7, 4_000));
        assert_ne!(play(&levels, 7, 4_000), play(&levels, 8, 4_000));
    }

    #[test]
    fn rounds_among_bots_end_and_add_up() {
        for levels in [vec![Easy; 4], vec![Medium; 4], vec![Hard; 4], vec![Easy, Medium, Hard]] {
            let total = series(&levels, 2, 11_500);
            assert!(total.rounds() >= 2, "{levels:?} {total:?}");
            // Jeder Sieg ist ein Punkt, sonst gibt es keine.
            assert_eq!(total.scores, total.wins, "{levels:?}");
            // Niemand bleibt hängen: Länger als ein paar Sekunden steht keiner herum.
            assert!(total.idle < 10 * crate::TICK_RATE, "{levels:?} {total:?}");
            assert!(total.bombs.iter().all(|&bombs| bombs > 50), "{levels:?} {total:?}");
        }
    }

    #[test]
    fn a_full_field_of_bots_plays_too() {
        let total = series(&[Hard, Medium, Easy, Hard, Medium, Easy, Hard, Medium], 1, 11_500);
        assert!(total.rounds() >= 1, "{total:?}");
        assert_eq!(total.scores, total.wins);
        assert!(total.idle < 10 * crate::TICK_RATE, "{total:?}");
    }

    /// Ungestört gibt es zu jeder Bombe einen Fluchtweg, der bis zum Ende offen bleibt.
    #[test]
    fn careful_bots_survive_their_own_bombs() {
        for level in [Medium, Hard] {
            let total = series(&[level], 10, 6_000);
            assert!(total.bombs[0] > 300, "{level:?} {total:?}");
            assert!(total.deaths[0] * 300 <= total.bombs[0], "{level:?} {total:?}");
        }
    }

    /// Verlangt, dass die höhere Stufe öfter gewinnt und die niedrigere mindestens
    /// anderthalbmal so oft stirbt.
    fn assert_outplays(high: Level, low: Level) {
        let (wins, deaths) = duel(low, high, 3, 10_000);
        assert!(wins[1] > wins[0], "Siege {wins:?}");
        assert!(deaths[0] * 2 >= deaths[1] * 3, "Tode {deaths:?}");
    }

    #[test]
    fn medium_outplays_easy() {
        assert_outplays(Medium, Easy);
    }

    #[test]
    fn hard_outplays_medium() {
        assert_outplays(Hard, Medium);
    }

    #[test]
    fn hard_outplays_easy() {
        assert_outplays(Hard, Easy);
    }

    /// Bis zu sieben Bots rechnen je Schritt beim Starter mit, 60-mal in der Sekunde.
    /// Die Schranke ist weit: Sie gilt auch ohne Optimierung und auf lahmen Rechnern.
    #[test]
    fn a_step_is_cheap() {
        let (seats, ticks) = (8, 3_000);
        let started = Instant::now();
        play(&vec![Hard; seats], 1, ticks);
        let per_step = started.elapsed() / (ticks * seats as u32);
        assert!(per_step.as_micros() < 500, "{per_step:?} je Schritt");
    }

    /// Zahlen zur Tabelle der Stufen: `cargo test -p lancenter-arena --release -- --ignored
    /// --nocapture measure`.
    #[test]
    #[ignore = "Messung, dauert"]
    fn measure() {
        let (seeds, ticks) = (30, 20_000);
        for level in Level::ALL {
            let alone = series(&[level], 100, 10_000);
            println!("{level:?} allein: {} Tode bei {} Bomben", alone.deaths[0], alone.bombs[0]);
            for seats in [4, 8] {
                let started = Instant::now();
                let total = series(&vec![level; seats], seeds, ticks);
                let per_step = started.elapsed() / (seeds as u32 * ticks * seats as u32);
                println!(
                    "{level:?} x {seats}: {} Siege, {} Unentschieden, {} Tode, davon {} in der \
                     eigenen Bombe, {} Bomben, längster Stillstand {} Schritte, {per_step:?} je \
                     Schritt samt Welt",
                    total.wins.iter().sum::<u32>(),
                    total.draws,
                    total.deaths.iter().sum::<u32>(),
                    total.own.iter().sum::<u32>(),
                    total.bombs.iter().sum::<u32>(),
                    total.idle,
                );
            }
        }
        for (low, high) in [(Easy, Medium), (Medium, Hard), (Easy, Hard)] {
            let (wins, deaths) = duel(low, high, seeds, ticks);
            println!("{low:?} gegen {high:?}: Siege {wins:?}, Tode {deaths:?}");
        }
    }
}
