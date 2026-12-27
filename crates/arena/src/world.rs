//! Verbindliche Spielwelt der Arena und ihre Regeln.

use std::collections::BTreeMap;

use lancenter_realtime::Rng;

use crate::{
    Bomb, Extra, ExtraKind, FLAME_TICKS, FUSE_TICKS, GRID_HEIGHT, GRID_WIDTH, Input, JOIN_TICKS,
    MAX_BOMBS, MAX_EXTRAS, MAX_PLAYERS, MAX_RANGE, MAX_SPEED_EXTRAS, Obstacles, PAUSE_TICKS, Phase,
    PlayerId, PlayerState, Position, RESPAWN_TICKS, ROUND_TICKS, START_BOMBS, START_RANGE, State,
    TICKS_PER_SNAPSHOT, Tile, TileSet, blast, step,
};

/// Startplätze nach Platznummer: erst die Ecken, gegenüberliegende zuerst, dann die
/// Mitten der Ränder. Dort steht nie eine Säule.
const SPAWNS: [(u8, u8); MAX_PLAYERS] = [
    (0, 0),
    (GRID_WIDTH - 1, GRID_HEIGHT - 1),
    (GRID_WIDTH - 1, 0),
    (0, GRID_HEIGHT - 1),
    (GRID_WIDTH / 2, 0),
    (GRID_WIDTH / 2, GRID_HEIGHT - 1),
    (0, GRID_HEIGHT / 2),
    (GRID_WIDTH - 1, GRID_HEIGHT / 2),
];

/// Anteil der freien Kacheln, auf denen ein Block steht, und Anteil der Blöcke mit Extra.
const BLOCK_PERCENT: u32 = 75;
const EXTRA_PERCENT: u32 = 30;

/// Mitte der Startkachel.
fn spawn_position(id: PlayerId) -> Position {
    let (x, y) = SPAWNS.get(usize::from(id.0)).copied().unwrap_or_default();
    Position { x: f32::from(x) + 0.5, y: f32::from(y) + 0.5 }
}

/// Ob die Kachel frei bleiben muss: Jeder braucht am Start Platz für die erste Bombe
/// und eine Ecke, hinter der er vor ihr sicher ist.
fn near_spawn(tile: Tile) -> bool {
    SPAWNS.iter().any(|&(x, y)| tile.x().abs_diff(x) <= 1 && tile.y().abs_diff(y) <= 1)
}

#[derive(Debug)]
struct Player {
    state: PlayerState,
    /// Schritte bis zur Rückkehr; zählt nur, wenn jemand allein spielt.
    respawn: u16,
    /// Ob er seit Beginn der Runde schon einmal nicht bereit war. Sonst zählte eine verspätete
    /// Eingabe von vorher.
    asked: bool,
}

impl Player {
    fn new(id: PlayerId) -> Self {
        let state = PlayerState {
            id,
            ready: false,
            position: spawn_position(id),
            alive: true,
            bombs: START_BOMBS,
            range: START_RANGE,
            speed_extras: 0,
            score: 0,
        };
        Self { state, respawn: 0, asked: false }
    }

    /// Zurück an den Start, mit der Ausstattung vom Anfang. Die Punkte bleiben.
    fn restart(&mut self) {
        let score = self.state.score;
        *self = Self::new(self.state.id);
        self.state.score = score;
    }

    fn collect(&mut self, kind: ExtraKind) {
        let (value, limit) = match kind {
            ExtraKind::Bomb => (&mut self.state.bombs, MAX_BOMBS),
            ExtraKind::Range => (&mut self.state.range, MAX_RANGE),
            ExtraKind::Speed => (&mut self.state.speed_extras, MAX_SPEED_EXTRAS),
        };
        *value = value.saturating_add(1).min(limit);
    }
}

/// Verbindlicher Spielzustand beim ausrichtenden Rechner.
#[derive(Debug)]
pub struct World {
    rng: Rng,
    round: u16,
    phase: Phase,
    players: BTreeMap<PlayerId, Player>,
    blocks: TileSet,
    /// Extras, die noch in Blöcken stecken. Mitspieler erfahren davon nichts.
    hidden: BTreeMap<Tile, ExtraKind>,
    extras: BTreeMap<Tile, ExtraKind>,
    bombs: Vec<Bomb>,
    /// Brennende Kacheln und wie viele Schritte sie noch brennen.
    flames: BTreeMap<Tile, u8>,
}

impl lancenter_realtime::World for World {
    type Input = Input;
    type State = State;
    const TICKS_PER_SNAPSHOT: u32 = TICKS_PER_SNAPSHOT;

    /// Derselbe Startwert ergibt dieselbe Folge von Spielfeldern.
    fn new(seed: u64) -> Self {
        let mut world = Self {
            rng: Rng::new(seed),
            round: 0,
            phase: Phase::Free,
            players: BTreeMap::new(),
            blocks: TileSet::EMPTY,
            hidden: BTreeMap::new(),
            extras: BTreeMap::new(),
            bombs: Vec::new(),
            flames: BTreeMap::new(),
        };
        world.start_round();
        world
    }

    /// Setzt einen neuen Spieler auf den ersten freien Platz. `None`, wenn das Spiel
    /// voll ist.
    ///
    /// Der zweite Spieler beginnt die erste Runde. Vor dem Start ist jeder sofort dabei. Wer
    /// in eine laufende Runde platzt, sieht zu und spielt ab der nächsten mit; nur ganz am
    /// Anfang ([`JOIN_TICKS`]) kommt er noch hinein.
    fn spawn(&mut self) -> Option<PlayerId> {
        let id = (0..MAX_PLAYERS as u8).map(PlayerId).find(|id| !self.players.contains_key(id))?;
        let mut player = Player::new(id);
        player.state.alive = match self.phase {
            Phase::Free | Phase::Waiting => true,
            Phase::Playing { ticks_left } => ticks_left > ROUND_TICKS - JOIN_TICKS,
            Phase::Over { .. } => false,
        };
        self.players.insert(id, player);
        if self.phase == Phase::Free && self.players.len() > 1 {
            self.start_round();
        }
        Some(id)
    }

    /// Entfernt einen Spieler. Seine Bomben bleiben liegen.
    fn remove(&mut self, id: PlayerId) {
        let Some(player) = self.players.remove(&id) else { return };
        match self.phase {
            // Ein Punkt für eine verlassene Runde wäre geschenkt. Der Letzte spielt frei
            // weiter; warten noch andere, stehen nach der Pause alle wieder am Start.
            Phase::Waiting | Phase::Playing { .. } if self.players.len() < 2 => {
                self.phase = Phase::Free;
            }
            Phase::Playing { .. } if player.state.alive && self.alive() < 2 => {
                self.phase = Phase::Over { winner: None, ticks_left: PAUSE_TICKS };
            }
            // Sonst stünde dort der Name dessen, der den Platz als Nächster bekommt.
            Phase::Over { winner: Some(winner), ticks_left } if winner == id => {
                self.phase = Phase::Over { winner: None, ticks_left };
            }
            _ => {}
        }
    }

    /// Führt eine Eingabe aus: bewegen, Extra aufsammeln, Bombe legen; vor dem Start zählt
    /// nur, ob jemand bereit ist. Tote und Unbekannte bleiben ohne Wirkung.
    fn apply(&mut self, id: PlayerId, input: Input) {
        if self.phase == Phase::Waiting {
            if let Some(player) = self.players.get_mut(&id) {
                player.state.ready = input.ready() && player.asked;
                player.asked |= !input.ready();
            }
            return;
        }
        let obstacles = self.obstacles();
        let Some(player) = self.players.get_mut(&id).filter(|player| player.state.alive) else {
            return;
        };
        let speed = player.state.speed();
        player.state.position = step(player.state.position, input, speed, &obstacles);
        let tile = Tile::containing(player.state.position);
        if let Some(kind) = self.extras.remove(&tile) {
            player.collect(kind);
        }
        if input.bomb()
            && self.bombs.iter().filter(|bomb| bomb.owner == id).count()
                < usize::from(player.state.bombs)
            && self.bombs.iter().all(|bomb| bomb.tile != tile)
        {
            self.bombs.push(Bomb { tile, fuse: FUSE_TICKS, range: player.state.range, owner: id });
        }
    }

    /// Lässt die Zeit um einen Simulationsschritt weiterlaufen: Zündschnüre,
    /// Explosionen, Flammen, Tode und der Ablauf der Runden.
    fn advance(&mut self) {
        self.burn();
        self.kill();
        self.referee();
    }

    /// Zustand für die Mitspieler.
    fn state(&self) -> State {
        State {
            round: self.round,
            phase: self.phase,
            players: self.players.values().map(|player| player.state).collect(),
            blocks: self.blocks,
            flames: self.flames.keys().copied().collect(),
            bombs: self.bombs.clone(),
            extras: self.extras.iter().map(|(&tile, &kind)| Extra { tile, kind }).collect(),
        }
    }
}

impl World {
    /// Beginnt die Runde, auch wenn noch nicht alle bereit sind.
    pub fn begin(&mut self) {
        if self.phase == Phase::Waiting {
            self.phase = Phase::Playing { ticks_left: ROUND_TICKS };
        }
    }

    /// Bricht die laufende Runde ohne Sieger ab. Alle stehen wieder am Start und warten.
    pub fn abort(&mut self) {
        if self.is_running() {
            self.start_round();
        }
    }

    /// Siehe [`Phase::is_running`].
    pub fn is_running(&self) -> bool {
        self.phase.is_running()
    }

    fn alive(&self) -> usize {
        self.players.values().filter(|player| player.state.alive).count()
    }

    fn obstacles(&self) -> Obstacles {
        Obstacles { blocks: self.blocks, bombs: self.bombs.iter().map(|bomb| bomb.tile).collect() }
    }

    fn burn(&mut self) {
        self.flames.retain(|_, ticks| {
            *ticks = ticks.saturating_sub(1);
            *ticks > 0
        });
        for bomb in &mut self.bombs {
            bomb.fuse = bomb.fuse.saturating_sub(1);
        }
        // Blöcke verschwinden erst nach allen Explosionen dieses Schritts. Sonst
        // schlüge eine Kettenreaktion durch mehrere Blöcke hintereinander.
        let mut burnt = TileSet::EMPTY;
        while let Some(index) = self
            .bombs
            .iter()
            .position(|bomb| bomb.fuse == 0 || self.flames.contains_key(&bomb.tile))
        {
            let bomb = self.bombs.swap_remove(index);
            for tile in blast(bomb.tile, bomb.range, &self.blocks).iter() {
                self.flames.insert(tile, FLAME_TICKS);
                if self.blocks.contains(tile) {
                    burnt.insert(tile);
                } else {
                    self.extras.remove(&tile);
                }
            }
        }
        for tile in burnt.iter() {
            self.blocks.remove(tile);
            // Das Extra liegt schon in den Flammen des eigenen Blocks, übersteht sie
            // aber: Nur eine neue Explosion zerstört es.
            if let Some(kind) = self.hidden.remove(&tile) {
                self.extras.insert(tile, kind);
            }
        }
    }

    fn kill(&mut self) {
        let free = self.phase == Phase::Free;
        for player in self.players.values_mut() {
            if player.state.alive {
                // Es zählt die Kachel unter dem Mittelpunkt: Wer nur mit dem Rand in
                // die Nachbarkachel ragt, kommt davon.
                if self.flames.contains_key(&Tile::containing(player.state.position)) {
                    player.state.alive = false;
                    player.respawn = RESPAWN_TICKS;
                }
            } else if free {
                player.respawn = player.respawn.saturating_sub(1);
                if player.respawn == 0 {
                    player.restart();
                }
            }
        }
    }

    fn referee(&mut self) {
        match self.phase {
            Phase::Free => {
                // Ohne Blöcke gäbe es allein nichts mehr zu tun.
                if self.blocks.is_empty() && self.bombs.is_empty() && self.flames.is_empty() {
                    self.start_round();
                }
            }
            Phase::Waiting => {
                if self.players.values().all(|player| player.state.ready) {
                    self.begin();
                }
            }
            Phase::Playing { ticks_left } => {
                let mut alive = self.players.values_mut().filter(|player| player.state.alive);
                let (winner, other) = (alive.next(), alive.next());
                if other.is_none() {
                    let winner = winner.map(|player| {
                        player.state.score = player.state.score.saturating_add(1);
                        player.state.id
                    });
                    self.phase = Phase::Over { winner, ticks_left: PAUSE_TICKS };
                } else if ticks_left <= 1 {
                    self.phase = Phase::Over { winner: None, ticks_left: PAUSE_TICKS };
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

    /// Baut ein neues Feld und stellt alle an den Start.
    fn start_round(&mut self) {
        self.round = self.round.wrapping_add(1);
        self.blocks = TileSet::EMPTY;
        self.hidden.clear();
        self.extras.clear();
        self.bombs.clear();
        self.flames.clear();
        for tile in Tile::all().filter(|&tile| !tile.is_pillar() && !near_spawn(tile)) {
            if !self.rng.chance(BLOCK_PERCENT) {
                continue;
            }
            self.blocks.insert(tile);
            if self.hidden.len() < MAX_EXTRAS && self.rng.chance(EXTRA_PERCENT) {
                let kind = match self.rng.draw() % 5 {
                    0 | 1 => ExtraKind::Bomb,
                    2 | 3 => ExtraKind::Range,
                    _ => ExtraKind::Speed,
                };
                self.hidden.insert(tile, kind);
            }
        }
        self.players.values_mut().for_each(Player::restart);
        self.phase = if self.players.len() > 1 { Phase::Waiting } else { Phase::Free };
    }
}

#[cfg(test)]
mod tests {
    use lancenter_realtime::World as _;

    use super::*;
    use crate::{PLAYER_SIZE, PLAYER_SPEED, SPEED_PER_EXTRA, TileKind};

    const RIGHT: (f32, f32) = (1.0, 0.0);
    const LEFT: (f32, f32) = (-1.0, 0.0);
    const DOWN: (f32, f32) = (0.0, 1.0);
    /// Dieser Block bleibt in [`cleared`] stehen. Er liegt abseits aller Startplätze
    /// und verhindert, dass ein einzelner Spieler sofort ein neues Feld bekommt.
    const REST: (u8, u8) = (10, 10);

    fn drop_bomb() -> Input {
        Input::default().with_bomb(true)
    }

    fn tile(x: u8, y: u8) -> Tile {
        Tile::new(x, y).unwrap()
    }

    /// Eben begonnene Runde mit so vielen Spielern und nur einem Block.
    fn cleared(players: usize) -> World {
        let mut world = World::new(7);
        for _ in 0..players {
            world.spawn().unwrap();
        }
        world.start_round();
        world.begin();
        world.blocks = [tile(REST.0, REST.1)].into_iter().collect();
        world.hidden.clear();
        world
    }

    /// Der Spieler hält die Richtung so viele Schritte lang.
    fn walk(world: &mut World, id: PlayerId, (x, y): (f32, f32), ticks: u32) {
        for _ in 0..ticks {
            world.apply(id, Input::towards(x, y));
            world.advance();
        }
    }

    fn wait(world: &mut World, ticks: u32) {
        (0..ticks).for_each(|_| world.advance());
    }

    fn player(world: &World, id: PlayerId) -> PlayerState {
        world.players[&id].state
    }

    fn bomb(x: u8, y: u8, fuse: u8, range: u8) -> Bomb {
        Bomb { tile: tile(x, y), fuse, range, owner: PlayerId(7) }
    }

    fn flames(world: &World) -> Vec<Tile> {
        world.state().flames.iter().collect()
    }

    #[test]
    fn world_is_limited_and_reuses_free_slots() {
        let mut world = World::new(1);
        let ids: Vec<_> = (0..MAX_PLAYERS).map(|_| world.spawn().unwrap()).collect();
        assert_eq!(world.spawn(), None);
        world.remove(ids[2]);
        assert_eq!(world.spawn(), Some(ids[2]));
    }

    #[test]
    fn every_field_has_pillars_blocks_and_free_starts() {
        for seed in 0..200 {
            let mut world = World::new(seed);
            let ids: Vec<_> = (0..MAX_PLAYERS).map(|_| world.spawn().unwrap()).collect();
            let state = world.state();
            assert!(state.blocks.len() > 40, "{seed}");
            assert!(state.blocks.iter().all(|tile| !tile.is_pillar()), "{seed}");
            assert!(world.hidden.len() <= MAX_EXTRAS && world.hidden.len() > 5, "{seed}");
            assert!(world.hidden.keys().all(|&tile| state.blocks.contains(tile)), "{seed}");
            assert!(state.extras.is_empty() && state.bombs.is_empty());
            let mut starts = TileSet::EMPTY;
            for id in ids {
                let start = Tile::containing(player(&world, id).position);
                assert_eq!(start.center(), player(&world, id).position);
                starts.insert(start);
                // Vor der eigenen Bombe ist sicher, wer um eine Ecke kommt.
                let free = |dx, dy| {
                    start.offset(dx, dy).is_some_and(|tile| state.tile(tile) == TileKind::Floor)
                };
                let (sideways, upright) = (free(1, 0) || free(-1, 0), free(0, 1) || free(0, -1));
                let diagonal = [(1, 1), (-1, 1), (1, -1), (-1, -1)];
                let corner = diagonal.iter().any(|&(dx, dy)| free(dx, dy));
                assert!((sideways || upright) && (sideways && upright || corner), "{seed}");
            }
            assert_eq!(starts.len(), MAX_PLAYERS, "jeder hat seinen eigenen Start");
        }
    }

    #[test]
    fn the_seed_decides_the_fields() {
        let field = |seed| World::new(seed).state().blocks;
        assert_eq!(field(3), field(3));
        assert_ne!(field(3), field(4));
        let mut world = World::new(3);
        let first = world.state().blocks;
        world.start_round();
        assert_ne!(world.state().blocks, first);
    }

    #[test]
    fn figures_walk_off_their_own_bomb_but_not_back() {
        let mut world = cleared(1);
        let id = PlayerId(0);
        world.apply(id, drop_bomb());
        let own = Bomb { tile: tile(0, 0), fuse: FUSE_TICKS, range: START_RANGE, owner: id };
        assert_eq!(world.state().bombs, [own]);
        walk(&mut world, id, RIGHT, 40);
        assert!(player(&world, id).position.x > 2.5);
        walk(&mut world, id, LEFT, 60);
        let stopped = player(&world, id).position;
        assert!((stopped.x - (1.0 + PLAYER_SIZE / 2.0)).abs() < 1e-3, "{stopped:?}");
    }

    #[test]
    fn bombs_are_limited_and_come_back_after_the_explosion() {
        let mut world = cleared(1);
        let id = PlayerId(0);
        world.apply(id, drop_bomb());
        world.apply(id, drop_bomb());
        assert_eq!(world.bombs.len(), 1, "nur eine je Kachel");
        walk(&mut world, id, RIGHT, 30);
        world.apply(id, drop_bomb());
        assert_eq!(world.bombs.len(), 1, "nur eine gleichzeitig");
        world.players.get_mut(&id).unwrap().state.bombs = 2;
        world.apply(id, drop_bomb());
        assert_eq!(world.bombs.len(), 2);
        // Um die Ecke in Sicherheit, bis beide explodiert sind.
        walk(&mut world, id, DOWN, 60);
        wait(&mut world, u32::from(FUSE_TICKS));
        assert!(world.bombs.is_empty() && player(&world, id).alive);
        world.apply(id, drop_bomb());
        assert_eq!(world.bombs.len(), 1);
    }

    #[test]
    fn explosions_reach_as_far_as_their_range_and_fade() {
        let mut world = cleared(1);
        world.blocks = [tile(4, 2), tile(5, 2)].into_iter().collect();
        world.bombs.push(bomb(2, 2, 2, 3));
        world.advance();
        assert!(flames(&world).is_empty() && world.state().bombs[0].fuse == 1);
        world.advance();
        assert_eq!(world.bombs, []);
        let expected = blast(tile(2, 2), 3, &[tile(4, 2)].into_iter().collect());
        assert_eq!(world.state().flames, expected);
        assert_eq!(expected.len(), 10);
        // Genau ein Block je Richtung.
        assert_eq!(world.state().blocks.iter().collect::<Vec<_>>(), [tile(5, 2)]);
        wait(&mut world, u32::from(FLAME_TICKS) - 1);
        assert_eq!(world.state().flames, expected);
        world.advance();
        assert_eq!(flames(&world), []);
    }

    #[test]
    fn flames_set_off_other_bombs_at_once() {
        let mut world = cleared(1);
        world.blocks = [tile(7, 2), tile(8, 2)].into_iter().collect();
        world.bombs.extend([bomb(6, 2, 100, 2), bomb(2, 2, 1, 2), bomb(4, 2, 100, 2)]);
        world.advance();
        assert_eq!(world.bombs, []);
        let burning = world.state().flames;
        assert!(burning.contains(tile(7, 2)) && !burning.contains(tile(8, 2)));
        // Auch die Kette nimmt nur den ersten Block.
        assert_eq!(world.state().blocks.iter().collect::<Vec<_>>(), [tile(8, 2)]);
    }

    #[test]
    fn extras_appear_are_collected_and_burn() {
        let mut world = cleared(1);
        let id = PlayerId(0);
        for (x, kind) in [(2, ExtraKind::Bomb), (4, ExtraKind::Range), (6, ExtraKind::Speed)] {
            world.blocks.insert(tile(x, 0));
            world.hidden.insert(tile(x, 0), kind);
        }
        assert!(world.state().extras.is_empty(), "noch versteckt");
        world.bombs.push(bomb(3, 0, 1, 1));
        world.advance();
        let extra = |x, kind| Extra { tile: tile(x, 0), kind };
        // Beide liegen in den Flammen ihres Blocks und überstehen sie.
        let revealed = [extra(2, ExtraKind::Bomb), extra(4, ExtraKind::Range)];
        assert_eq!(world.state().extras, revealed);
        wait(&mut world, u32::from(FLAME_TICKS));
        assert_eq!(world.state().extras, revealed);

        walk(&mut world, id, RIGHT, 30);
        let collected = player(&world, id);
        assert_eq!((collected.bombs, collected.range), (START_BOMBS + 1, START_RANGE));
        assert_eq!(world.state().extras, [extra(4, ExtraKind::Range)]);

        // Eine neue Explosion zerstört das offene Extra und legt das nächste frei.
        world.bombs.push(bomb(5, 0, 1, 1));
        world.advance();
        assert_eq!(world.state().extras, [extra(6, ExtraKind::Speed)]);
        wait(&mut world, u32::from(FLAME_TICKS));
        walk(&mut world, id, RIGHT, 80);
        let fast = player(&world, id);
        assert_eq!(fast.speed_extras, 1);
        assert!((fast.speed() - PLAYER_SPEED - SPEED_PER_EXTRA).abs() < 1e-6);
        assert_eq!(world.state().extras, []);
    }

    #[test]
    fn extras_have_limits() {
        let mut world = cleared(1);
        let id = PlayerId(0);
        for kind in [ExtraKind::Bomb, ExtraKind::Range, ExtraKind::Speed] {
            for _ in 0..20 {
                world.extras.insert(tile(0, 0), kind);
                world.apply(id, Input::default());
            }
        }
        let full = player(&world, id);
        assert_eq!(
            (full.bombs, full.range, full.speed_extras),
            (MAX_BOMBS, MAX_RANGE, MAX_SPEED_EXTRAS)
        );
    }

    #[test]
    fn alone_death_is_only_a_short_break() {
        let mut world = cleared(1);
        let id = PlayerId(0);
        world.extras.insert(tile(1, 0), ExtraKind::Range);
        walk(&mut world, id, RIGHT, 20);
        world.apply(id, drop_bomb());
        wait(&mut world, u32::from(FUSE_TICKS) - 1);
        assert!(player(&world, id).alive);
        world.advance();
        let dead = player(&world, id);
        assert!(!dead.alive && dead.range == START_RANGE + 1);
        walk(&mut world, id, RIGHT, u32::from(RESPAWN_TICKS) - 1);
        assert_eq!(player(&world, id), dead, "Tote bewegen sich nicht");
        world.advance();
        let back = player(&world, id);
        assert!(back.alive && back.range == START_RANGE);
        assert_eq!(back.position, tile(0, 0).center());
        assert_eq!(world.state().phase, Phase::Free);
    }

    #[test]
    fn alone_a_cleared_field_is_rebuilt() {
        let mut world = World::new(5);
        world.spawn();
        let round = world.state().round;
        world.blocks = [tile(2, 0)].into_iter().collect();
        world.bombs.push(bomb(3, 0, 1, 1));
        wait(&mut world, u32::from(FLAME_TICKS));
        assert_eq!((world.state().round, world.state().blocks.len()), (round, 0));
        world.advance();
        assert_eq!(world.state().round, round + 1);
        assert!(world.state().blocks.len() > 40);
    }

    #[test]
    fn the_last_survivor_wins_the_round() {
        let mut world = cleared(3);
        let [a, b, c] = [0, 1, 2].map(PlayerId);
        let round = world.state().round;
        assert_eq!(world.state().phase, Phase::Playing { ticks_left: ROUND_TICKS });
        world.flames.insert(Tile::containing(player(&world, a).position), 5);
        world.advance();
        assert!(!player(&world, a).alive);
        assert_eq!(world.state().phase, Phase::Playing { ticks_left: ROUND_TICKS - 1 });
        world.flames.insert(Tile::containing(player(&world, c).position), 5);
        world.advance();
        assert_eq!(world.state().phase, Phase::Over { winner: Some(b), ticks_left: PAUSE_TICKS });
        assert_eq!([a, b, c].map(|id| player(&world, id).score), [0, 1, 0]);

        // In der Pause ändert auch der Tod des Siegers nichts mehr.
        world.flames.insert(Tile::containing(player(&world, b).position), 5);
        wait(&mut world, u32::from(PAUSE_TICKS) - 1);
        assert_eq!(world.state().phase, Phase::Over { winner: Some(b), ticks_left: 1 });
        assert_eq!(world.state().round, round);
        world.advance();
        let state = world.state();
        assert_eq!(state.phase, Phase::Waiting);
        assert_eq!(state.round, round + 1);
        assert!(state.players.iter().all(|player| player.alive));
        assert!(state.flames.is_empty() && state.blocks.len() > 40);
        assert_eq!([a, b, c].map(|id| player(&world, id).score), [0, 1, 0]);
        world.begin();
        // Niemand wird nach dem Tod zurückgeholt, solange es um Punkte geht.
        world.flames.insert(Tile::containing(player(&world, a).position), 5);
        wait(&mut world, u32::from(RESPAWN_TICKS) + 10);
        assert!(!player(&world, a).alive);
    }

    #[test]
    fn a_round_without_survivor_or_past_the_limit_is_a_draw() {
        let mut world = cleared(2);
        for id in [0, 1].map(PlayerId) {
            world.flames.insert(Tile::containing(player(&world, id).position), 5);
        }
        world.advance();
        assert_eq!(world.state().phase, Phase::Over { winner: None, ticks_left: PAUSE_TICKS });

        let mut world = cleared(2);
        wait(&mut world, u32::from(ROUND_TICKS) - 1);
        assert_eq!(world.state().phase, Phase::Playing { ticks_left: 1 });
        world.advance();
        assert_eq!(world.state().phase, Phase::Over { winner: None, ticks_left: PAUSE_TICKS });
        assert!(world.state().players.iter().all(|player| player.alive && player.score == 0));
    }

    #[test]
    fn the_second_player_starts_the_first_round() {
        let mut world = World::new(9);
        let a = world.spawn().unwrap();
        walk(&mut world, a, RIGHT, 10);
        let (round, field) = (world.state().round, world.state().blocks);
        assert_eq!(world.state().phase, Phase::Free);
        let b = world.spawn().unwrap();
        let state = world.state();
        assert_eq!(state.phase, Phase::Waiting);
        assert_eq!(state.round, round + 1);
        assert_ne!(state.blocks, field);
        assert_eq!(player(&world, a).position, tile(0, 0).center());
        assert!(player(&world, b).alive);
    }

    /// Alle geben dieselbe Eingabe, so viele Schritte lang.
    fn all(world: &mut World, input: Input, ticks: u32) {
        for _ in 0..ticks {
            let ids: Vec<_> = world.players.keys().copied().collect();
            for id in ids {
                world.apply(id, input);
            }
            world.advance();
        }
    }

    #[test]
    fn a_round_starts_once_everyone_is_ready() {
        let mut world = World::new(5);
        let [a, b] = [0, 1].map(|_| world.spawn().unwrap());
        let ready = Input::towards(1.0, 0.0).with_bomb(true).with_ready(true);
        // Was noch von vorher unterwegs war, zählt nicht.
        all(&mut world, ready, 30);
        assert_eq!((world.phase, player(&world, a).ready), (Phase::Waiting, false));
        all(&mut world, Input::default(), 1);
        // Einer allein genügt nicht, und wer es sich anders überlegt, hält alle auf.
        for input in [ready, Input::default()] {
            world.apply(a, input);
            world.advance();
            assert_eq!((world.phase, player(&world, a).ready), (Phase::Waiting, input == ready));
        }
        assert_eq!(player(&world, a).position, tile(0, 0).center(), "niemand läuft vorher los");
        assert_eq!(world.bombs, []);
        all(&mut world, ready, 1);
        assert_eq!(world.phase, Phase::Playing { ticks_left: ROUND_TICKS });
        all(&mut world, ready, 1);
        assert!(player(&world, a).position.x > 0.5 && world.bombs.len() == 2);

        // Auf jemanden, der geht, wartet keiner mehr.
        let mut world = World::new(5);
        let c = [0, 1, 2].map(|_| world.spawn().unwrap())[2];
        for input in [Input::default(), ready] {
            for id in [a, b] {
                world.apply(id, input);
            }
            world.advance();
        }
        assert_eq!(world.phase, Phase::Waiting);
        world.remove(c);
        world.advance();
        assert!(world.is_running());
    }

    #[test]
    fn the_starter_need_not_wait() {
        let mut world = World::new(5);
        world.spawn().unwrap();
        world.begin();
        assert_eq!(world.phase, Phase::Free, "allein gibt es nichts zu beginnen");
        world.spawn().unwrap();
        world.begin();
        assert_eq!(world.phase, Phase::Playing { ticks_left: ROUND_TICKS });
        world.advance();
        world.begin();
        assert_eq!(world.phase, Phase::Playing { ticks_left: ROUND_TICKS - 1 });
    }

    #[test]
    fn an_aborted_round_has_no_winner_and_everyone_waits_again() {
        let mut world = cleared(3);
        let round = world.round;
        world.flames.insert(Tile::containing(player(&world, PlayerId(0)).position), 5);
        world.apply(PlayerId(1), drop_bomb());
        world.advance();
        world.abort();
        let state = world.state();
        assert_eq!((state.phase, state.round), (Phase::Waiting, round + 1));
        assert!(state.players.iter().all(|p| p.alive && !p.ready && p.score == 0));
        assert!(state.players.len() == 3 && state.bombs.is_empty() && state.flames.is_empty());
        // Wer wartet oder allein spielt, hat nichts abzubrechen.
        world.abort();
        world.remove(PlayerId(2));
        world.remove(PlayerId(1));
        assert_eq!(world.phase, Phase::Free);
        world.abort();
        assert_eq!(world.round, round + 1);
    }

    #[test]
    fn late_joiners_wait_for_the_next_round() {
        let mut world = cleared(2);
        wait(&mut world, u32::from(JOIN_TICKS) - 1);
        let prompt = world.spawn().unwrap();
        assert!(player(&world, prompt).alive, "die Runde hat eben erst begonnen");
        world.remove(prompt);
        world.advance();
        let late = world.spawn().unwrap();
        let waiting = player(&world, late);
        assert!(!waiting.alive);
        walk(&mut world, late, DOWN, 10);
        world.apply(late, drop_bomb());
        assert_eq!(player(&world, late), waiting);
        assert_eq!(world.bombs, []);
        assert!(matches!(world.state().phase, Phase::Playing { .. }), "zwei spielen noch");

        world.flames.insert(Tile::containing(player(&world, PlayerId(0)).position), 5);
        world.advance();
        assert!(matches!(world.state().phase, Phase::Over { winner: Some(PlayerId(1)), .. }));
        // Auch wer in der Pause kommt, wartet.
        let later = world.spawn().unwrap();
        assert!(!player(&world, later).alive);
        wait(&mut world, u32::from(PAUSE_TICKS));
        assert_eq!(world.phase, Phase::Waiting);
        assert!(player(&world, late).alive && player(&world, later).alive);
        // Vor dem Start ist jeder sofort dabei.
        let early = world.spawn().unwrap();
        assert!(player(&world, early).alive);
        world.begin();
        walk(&mut world, late, DOWN, 10);
        assert!(player(&world, late).position.y > waiting.position.y);
    }

    #[test]
    fn the_last_player_left_plays_on_alone() {
        let mut world = cleared(2);
        let [a, b] = [0, 1].map(PlayerId);
        world.flames.insert(Tile::containing(player(&world, a).position), 5);
        world.remove(b);
        assert_eq!(world.state().phase, Phase::Free);
        assert_eq!(world.state().players.len(), 1);
        world.advance();
        assert!(!player(&world, a).alive);
        wait(&mut world, u32::from(RESPAWN_TICKS));
        assert!(player(&world, a).alive && player(&world, a).score == 0);
        // Unbekannte Plätze bleiben ohne Wirkung.
        world.remove(b);
        world.apply(b, drop_bomb());
        assert_eq!(world.bombs, []);
    }

    #[test]
    fn leaving_never_gifts_a_point_or_a_wrong_name() {
        // B geht, C wartet noch auf seine erste Runde: A bekommt dafür keinen Punkt.
        let mut world = cleared(2);
        let [a, b] = [0, 1].map(PlayerId);
        wait(&mut world, u32::from(JOIN_TICKS) + 1);
        let c = world.spawn().unwrap();
        assert!(!player(&world, c).alive);
        world.remove(b);
        assert_eq!(world.state().phase, Phase::Over { winner: None, ticks_left: PAUSE_TICKS });
        wait(&mut world, u32::from(PAUSE_TICKS));
        assert_eq!(world.state().phase, Phase::Waiting);
        assert_eq!(
            [a, c].map(|id| (player(&world, id).alive, player(&world, id).score)),
            [(true, 0); 2]
        );

        // Geht der Sieger in der Pause, erbt sein Nachfolger am Platz den Sieg nicht.
        let mut world = cleared(3);
        world.flames.insert(Tile::containing(player(&world, b).position), 5);
        world.flames.insert(Tile::containing(player(&world, PlayerId(2)).position), 5);
        world.advance();
        assert_eq!(world.state().phase, Phase::Over { winner: Some(a), ticks_left: PAUSE_TICKS });
        world.remove(a);
        assert_eq!(world.spawn(), Some(a));
        assert_eq!(world.state().phase, Phase::Over { winner: None, ticks_left: PAUSE_TICKS });
    }

    #[test]
    fn the_state_never_outgrows_its_limits() {
        let mut world = cleared(MAX_PLAYERS);
        for id in (0..MAX_PLAYERS as u8).map(PlayerId) {
            for _ in 0..20 {
                world.players.get_mut(&id).unwrap().collect(ExtraKind::Bomb);
            }
            // Im Kreis laufen und dabei pausenlos Bomben legen, ohne dass Zeit vergeht.
            for step in 0..400 {
                let (x, y) = [RIGHT, DOWN, LEFT, (0.0, -1.0)][step / 20 % 4];
                world.apply(id, Input::towards(x, y).with_bomb(true));
            }
        }
        let bombs = world.state().bombs.len();
        assert!(bombs > MAX_PLAYERS && bombs <= MAX_PLAYERS * usize::from(MAX_BOMBS), "{bombs}");
    }
}
