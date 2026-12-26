use std::{collections::BTreeSet, time::Instant};

use lancenter_realtime::World as _;

use super::*;
use crate::{
    BonusKind, GRID_HEIGHT, GRID_WIDTH, MAX_CRATES, MAX_PROPS, MAX_SPARKS, MAX_STRIKES,
    PLAYER_SIZE, TICK_SECONDS, Upgrade,
};

const ME: PlayerId = PlayerId(0);
const RIGHT: f32 = 0.0;

/// Leerer Hof mit so vielen Spielern, noch in der Pause vor der ersten Welle.
fn world(players: usize) -> World {
    let mut world = World::new(5);
    for _ in 0..players {
        world.spawn().unwrap();
    }
    world
}

/// Laufende Welle, in der nichts von selbst erscheint und die nicht endet.
fn quiet(players: usize) -> World {
    let mut world = world(players);
    world.phase = Phase::Wave { remaining: 0 };
    world.pending = 1;
    world.arrival = u16::MAX;
    // Kisten störten nur.
    world.crates.clear();
    world.restock = vec![u16::MAX; MAX_CRATES];
    world
}

fn at(x: f32, y: f32) -> Position {
    Position { x, y }
}

fn put(world: &mut World, kind: EnemyKind, position: Position) -> u8 {
    let id = world.next_machine;
    world.next_machine += 1;
    world.machines.push(Machine::new(id, kind, position, 1.0));
    id
}

fn put_item(world: &mut World, kind: PropKind, (x, y): (u8, u8)) {
    world.items.push(Item::new(Tile::new(x, y).unwrap(), kind, Some(ME)));
    world.rebuild_obstacles();
}

fn me(world: &World) -> PlayerState {
    *world.state().player(ME).unwrap()
}

fn wait(world: &mut World, ticks: u32) {
    (0..ticks).for_each(|_| world.advance());
}

/// Wartet höchstens so lange darauf, dass der Spieler getroffen wird.
fn is_hit_within(world: &mut World, ticks: u32) -> bool {
    (0..ticks).any(|_| {
        world.advance();
        me(world).health < PLAYER_HEALTH
    })
}

/// Gibt dem Spieler alle Waffen, voll geladen, und stellt ihn auf freies Feld.
fn arm(world: &mut World, position: Position) {
    let player = world.players.get_mut(&ME).unwrap();
    player.state.unlocked = Weapon::Launcher;
    player.state.position = position;
    for (weapon, ammo) in Weapon::ALL.into_iter().zip(&mut player.ammo) {
        *ammo = weapon.capacity().unwrap_or(0);
    }
}

fn shoot(world: &mut World, weapon: Weapon, angle: f32) {
    world.apply(ME, Input::default().aiming(angle).holding(weapon).acting(Action::Fire));
}

#[test]
fn slots_are_limited_and_reused() {
    let mut world = world(MAX_PLAYERS);
    assert_eq!(world.spawn(), None);
    world.remove(PlayerId(3));
    assert_eq!(world.spawn(), Some(PlayerId(3)));
}

#[test]
fn an_empty_world_rests_and_starts_afresh() {
    let mut world = world(1);
    wait(&mut world, 1000);
    assert!(!world.machines.is_empty());
    world.remove(ME);
    let before = world.state();
    assert!(before.enemies.is_empty() && before.wave == 1);
    wait(&mut world, 1000);
    assert_eq!(world.state(), before);
    world.spawn().unwrap();
    assert!(me(&world).alive());
}

#[test]
fn waves_grow_with_number_and_players() {
    assert_eq!(wave_size(1, 1), 9);
    assert_eq!(wave_size(5, 1), 8, "halb so viele wie ohne Schredder");
    assert_eq!(wave_size(2, 1), 11);
    assert_eq!(wave_size(1, 2), 13);
    assert_eq!(wave_size(1, 3), 18);
    assert_eq!(wave_size(u16::MAX, 8), u16::MAX);
}

#[test]
fn a_wave_arrives_completely_and_ends_when_all_are_wrecked() {
    let mut world = world(1);
    wait(&mut world, u32::from(BREAK_TICKS));
    assert_eq!(world.state().phase, Phase::Wave { remaining: 9 });
    let mut wrecked = BTreeSet::new();
    for _ in 0..2000 {
        world.advance();
        wrecked.extend(world.machines.drain(..).map(|machine| machine.id));
        if world.wave == 2 {
            break;
        }
    }
    assert_eq!(wrecked.len(), 9);
    assert_eq!(world.state().phase, Phase::Break { ticks_left: CHOICE_TICKS });
}

#[test]
fn no_more_machines_than_allowed_the_rest_follows() {
    let mut world = world(8);
    world.wave = 51;
    wait(&mut world, u32::from(BREAK_TICKS));
    for _ in 0..3000 {
        world.players.values_mut().for_each(|player| player.state.health = 100);
        world.advance();
        assert!(world.machines.len() <= MAX_ENEMIES);
    }
    assert_eq!(world.machines.len(), MAX_ENEMIES);
    let ids: BTreeSet<_> = world.machines.iter().map(|machine| machine.id).collect();
    assert_eq!(ids.len(), MAX_ENEMIES, "jede hat ihre eigene Nummer");
    let pending = world.pending;
    world.machines.truncate(10);
    wait(&mut world, 60);
    assert!(world.pending < pending);
}

#[test]
fn stronger_kinds_appear_with_later_waves() {
    let kinds = |wave| -> Vec<_> {
        let all = (0..100).map(|roll| machines::kind_for(wave, false, roll));
        [EnemyKind::Collector, EnemyKind::Runner, EnemyKind::Welder, EnemyKind::Press]
            .into_iter()
            .filter(|&kind| all.clone().any(|other| other == kind))
            .collect()
    };
    assert_eq!([1, 2, 4, 6].map(|wave| kinds(wave).len()), [1, 2, 3, 4]);
    assert_eq!(machines::kind_for(2, true, 99), EnemyKind::Runner);
    assert_eq!(machines::kind_for(4, true, 99), EnemyKind::Welder);
    assert_eq!(machines::kind_for(6, true, 99), EnemyKind::Press);
    assert_eq!(machines::kind_for(10, true, 99), EnemyKind::Shredder);
}

#[test]
fn late_and_fallen_players_join_with_the_next_wave() {
    let mut world = quiet(2);
    world.players.get_mut(&ME).unwrap().hurt(200);
    let late = world.spawn().unwrap();
    wait(&mut world, 100);
    assert!(!me(&world).alive() && !world.state().player(late).unwrap().alive());
    world.pending = 0;
    world.advance();
    assert!(world.state().players.iter().all(|player| player.health == PLAYER_HEALTH));
    assert_eq!(world.wave, 2);
    let during_break = world.spawn().unwrap();
    assert!(world.state().player(during_break).unwrap().alive());
}

#[test]
fn when_all_have_fallen_a_new_round_starts_in_the_next_arena() {
    let mut world = quiet(2);
    for player in world.players.values_mut() {
        player.reward(10);
        player.state.unlocked = Weapon::Mine;
        player.hurt(200);
    }
    put_item(&mut world, PropKind::Barrel, (5, 9));
    world.advance();
    assert_eq!(world.state().phase, Phase::Over { ticks_left: OVER_TICKS });
    wait(&mut world, u32::from(OVER_TICKS));
    let state = world.state();
    assert_eq!((state.round, state.wave, state.layout), (2, 1, Layout::SortingHall));
    assert!(state.props.is_empty() && matches!(state.phase, Phase::Break { .. }));
    for player in &state.players {
        assert!(player.alive() && player.score == 0 && player.unlocked == Weapon::Riveter);
    }
}

#[test]
fn health_returns_after_a_calm_while() {
    let mut world = quiet(1);
    world.players.get_mut(&ME).unwrap().hurt(50);
    wait(&mut world, u32::from(CALM_TICKS));
    assert_eq!(me(&world).health, 50);
    wait(&mut world, TICK_RATE);
    assert_eq!(me(&world).health, 55);
    wait(&mut world, 20 * TICK_RATE);
    assert_eq!(me(&world).health, PLAYER_HEALTH);
}

#[test]
fn the_riveter_keeps_firing_at_its_own_pace() {
    let mut world = quiet(1);
    arm(&mut world, at(5.5, 9.5));
    put(&mut world, EnemyKind::Press, at(12.0, 9.5));
    for _ in 0..60 {
        shoot(&mut world, Weapon::Riveter, RIGHT);
        // Eine zweite Eingabe im selben Schritt bringt keinen zweiten Schuss.
        shoot(&mut world, Weapon::Riveter, RIGHT);
        world.advance();
    }
    assert!((world.machines[0].health - (400.0 - 3.0 * 15.0)).abs() < 0.01);
}

#[test]
fn ammunition_is_kept_per_weapon_and_runs_out() {
    let mut world = quiet(1);
    arm(&mut world, at(5.5, 9.5));
    for _ in 0..40 {
        shoot(&mut world, Weapon::Scatter, RIGHT);
        wait(&mut world, 60);
    }
    assert_eq!((me(&world).weapon, me(&world).ammo), (Weapon::Scatter, 0));
    world.apply(ME, Input::default().holding(Weapon::RapidRiveter));
    assert_eq!(me(&world).ammo, 120);
}

#[test]
fn locked_weapons_stay_locked() {
    let mut world = quiet(1);
    shoot(&mut world, Weapon::Launcher, RIGHT);
    assert_eq!(me(&world).weapon, Weapon::Riveter);
}

#[test]
fn shots_hit_the_first_machine_and_pass_other_players() {
    let mut world = quiet(2);
    arm(&mut world, at(5.5, 9.5));
    world.players.get_mut(&PlayerId(1)).unwrap().state.position = at(7.5, 9.5);
    put(&mut world, EnemyKind::Press, at(10.0, 9.5));
    put(&mut world, EnemyKind::Press, at(12.0, 9.5));
    shoot(&mut world, Weapon::Riveter, RIGHT);
    assert!(world.machines[0].health < 400.0 && world.machines[1].health >= 400.0);
    assert_eq!(world.state().players[1].health, PLAYER_HEALTH);
    let Some((Event { kind: EventKind::Shot { by, reach, .. }, .. }, _)) = world.events.last()
    else {
        panic!("Schuss gemeldet")
    };
    assert_eq!((*by, *reach), (ME, 16), "vier Kacheln bis zum Rand der Presse");
}

#[test]
fn barricades_and_walls_stop_shots() {
    let mut world = quiet(1);
    arm(&mut world, at(5.5, 9.5));
    put_item(&mut world, PropKind::Barricade, (8, 9));
    put(&mut world, EnemyKind::Press, at(12.0, 9.5));
    shoot(&mut world, Weapon::Riveter, RIGHT);
    assert!(world.machines[0].health >= 400.0);
    assert_eq!(world.items[0].health, 200);
    // Im Hof steht bei (10, 4) eine Mauer.
    let mut world = quiet(1);
    arm(&mut world, at(7.5, 4.5));
    put(&mut world, EnemyKind::Press, at(13.5, 4.5));
    shoot(&mut world, Weapon::Riveter, RIGHT);
    assert!(world.machines[0].health >= 400.0);
}

#[test]
fn the_scatter_gun_hits_several_machines() {
    let mut world = quiet(1);
    arm(&mut world, at(5.5, 9.5));
    for y in [8.8, 9.5, 10.2] {
        put(&mut world, EnemyKind::Welder, at(9.0, y));
    }
    shoot(&mut world, Weapon::Scatter, RIGHT);
    assert!(world.machines.iter().all(|machine| machine.health < 150.0));
}

#[test]
fn streaks_multiply_unlock_and_fade() {
    let mut world = quiet(1);
    arm(&mut world, at(5.5, 9.5));
    world.players.get_mut(&ME).unwrap().state.unlocked = Weapon::Riveter;
    for _ in 0..5 {
        put(&mut world, EnemyKind::Runner, at(7.0, 9.5));
        world.machines[0].health = 1.0;
        world.players.get_mut(&ME).unwrap().cooldown = 0;
        shoot(&mut world, Weapon::Riveter, RIGHT);
        assert!(world.machines.is_empty());
    }
    let state = me(&world);
    assert_eq!((state.streak, state.score), (5, 15 * (1 + 2 + 3 + 4 + 5)));
    assert_eq!(state.unlocked, Weapon::RapidRiveter);
    wait(&mut world, u32::from(STREAK_TICKS));
    assert_eq!(me(&world).streak, 5);
    wait(&mut world, u32::from(DECAY_TICKS));
    assert_eq!(me(&world).streak, 4);
    wait(&mut world, 10 * u32::from(DECAY_TICKS));
    assert_eq!((me(&world).streak, me(&world).unlocked), (0, Weapon::RapidRiveter));
}

#[test]
fn a_long_streak_unlocks_everything_fully_loaded() {
    let mut player = Player::new(ME, Layout::Yard);
    (0..40).for_each(|_| player.reward(1));
    assert_eq!(player.state.unlocked, Weapon::Launcher);
    for weapon in Weapon::ALL {
        assert_eq!(player.ammo(weapon), weapon.capacity().unwrap_or(0));
    }
}

#[test]
fn explosions_hurt_machines_and_only_the_one_who_caused_them() {
    let mut world = quiet(2);
    arm(&mut world, at(5.5, 9.5));
    world.players.get_mut(&PlayerId(1)).unwrap().state.position = at(5.5, 10.5);
    put(&mut world, EnemyKind::Collector, at(6.8, 9.5));
    put(&mut world, EnemyKind::Collector, at(7.8, 9.5));
    shoot(&mut world, Weapon::Launcher, RIGHT);
    assert!(world.machines.is_empty());
    assert_eq!(me(&world).streak, 2);
    assert!(me(&world).alive() && me(&world).health < PLAYER_HEALTH);
    assert_eq!(world.state().players[1].health, PLAYER_HEALTH);
}

#[test]
fn barrels_and_mines_chain_but_never_twice() {
    let mut world = quiet(1);
    arm(&mut world, at(3.5, 9.5));
    for x in (7..27).step_by(2) {
        let kind = if x % 4 == 3 { PropKind::Barrel } else { PropKind::Mine };
        put_item(&mut world, kind, (x, 9));
    }
    put_item(&mut world, PropKind::Barricade, (9, 10));
    put(&mut world, EnemyKind::Collector, at(26.5, 9.5));
    for _ in 0..3 {
        shoot(&mut world, Weapon::Riveter, RIGHT);
        world.players.get_mut(&ME).unwrap().cooldown = 0;
    }
    assert!(world.items.iter().all(|item| item.kind == PropKind::Barricade));
    assert!(world.machines.is_empty(), "die Kette reicht bis ans Ende");
    assert_eq!(world.obstacles, world.state().obstacles());
    assert!(world.events.len() <= MAX_EVENTS);
}

#[test]
fn mines_wait_for_machines() {
    let mut world = quiet(1);
    arm(&mut world, at(3.5, 9.5));
    put_item(&mut world, PropKind::Mine, (4, 9));
    for _ in 0..60 {
        world.apply(ME, Input::towards(1.0, 0.0));
        world.advance();
    }
    assert_eq!(world.items.len(), 1, "Spieler laufen darüber");
    put(&mut world, EnemyKind::Collector, at(4.5, 9.5));
    world.advance();
    assert!(world.items.is_empty() && world.machines.is_empty());
}

#[test]
fn props_need_a_free_tile() {
    let try_at = |prepare: fn(&mut World)| {
        let mut world = quiet(2);
        arm(&mut world, at(5.5, 9.5));
        prepare(&mut world);
        let before = world.items.len();
        shoot(&mut world, Weapon::Barrel, RIGHT);
        assert_eq!(me(&world).ammo, if world.items.len() > before { 5 } else { 6 });
        world.items.len() > before
    };
    assert!(try_at(|_| {}));
    assert!(!try_at(|world| put_item(world, PropKind::Mine, (6, 9))));
    assert!(!try_at(|world| {
        put(world, EnemyKind::Collector, at(6.6, 9.5));
    }));
    assert!(!try_at(|world| {
        world.players.get_mut(&PlayerId(1)).unwrap().state.position = at(7.2, 9.5);
    }));
    assert!(!try_at(|world| world.crates.push(Tile::new(6, 9).unwrap())));
    // Mauer im Hof bei (10, 4), Tor bei (31, 3).
    assert!(!try_at(|world| arm(world, at(9.3, 4.5))));
    assert!(!try_at(|world| arm(world, at(30.3, 3.5))));
    assert!(!try_at(|world| {
        for index in 0..MAX_PROPS as u8 {
            put_item(world, PropKind::Mine, (index % 30, 14 + index / 30));
        }
    }));
}

#[test]
fn crates_refill_one_unlocked_weapon_and_come_back() {
    let mut world = world(1);
    arm(&mut world, at(5.5, 9.5));
    let tile = Tile::new(5, 9).unwrap();
    world.crates = vec![tile];
    world.apply(ME, Input::default());
    assert_eq!(world.crates, [tile], "alles voll, die Kiste bleibt");
    let player = world.players.get_mut(&ME).unwrap();
    player.state.unlocked = Weapon::Scatter;
    player.ammo = [0; 7];
    world.apply(ME, Input::default());
    assert_eq!(world.crates.len(), 0);
    let player = &world.players[&ME];
    let full = |weapon: Weapon| Some(player.ammo(weapon)) == weapon.capacity();
    assert!(full(Weapon::RapidRiveter) != full(Weapon::Scatter), "genau eine");
    assert_eq!(player.ammo(Weapon::Barrel), 0, "noch nicht frei");
    world.phase = Phase::Break { ticks_left: u16::MAX };
    wait(&mut world, u32::from(supplies::CRATE_TICKS) - 1);
    assert_eq!(world.crates.len(), 0);
    wait(&mut world, 60);
    assert_eq!(world.crates.len(), 1);
}

#[test]
fn there_is_a_crate_for_every_two_players() {
    for (players, crates) in [(1, 1), (2, 1), (3, 2), (8, 4)] {
        let mut world = world(players);
        wait(&mut world, 200);
        assert_eq!(world.crates.len(), crates);
        assert!(world.crates.iter().all(|&tile| !world.layout.is_wall(tile)));
    }
}

#[test]
fn touch_hurts_only_now_and_then() {
    let mut world = quiet(1);
    arm(&mut world, at(5.5, 9.5));
    put(&mut world, EnemyKind::Collector, at(6.1, 9.5));
    world.advance();
    assert_eq!(me(&world).health, 90);
    wait(&mut world, 44);
    assert_eq!(me(&world).health, 90);
    world.advance();
    assert_eq!(me(&world).health, 80);
}

#[test]
fn welders_throw_sparks_that_can_be_dodged_and_blocked() {
    let throw = |dodge: bool, barricade: bool| {
        let mut world = quiet(1);
        arm(&mut world, at(5.5, 9.5));
        put(&mut world, EnemyKind::Welder, at(12.0, 9.5));
        while world.balls.is_empty() {
            world.advance();
        }
        world.machines.clear();
        if barricade {
            put_item(&mut world, PropKind::Barricade, (8, 9));
        }
        for _ in 0..240 {
            world.apply(ME, Input::towards(0.0, if dodge { 1.0 } else { 0.0 }));
            world.advance();
        }
        assert!(world.balls.is_empty());
        me(&world).health
    };
    assert_eq!(throw(false, false), PLAYER_HEALTH - 25);
    assert_eq!(throw(true, false), PLAYER_HEALTH);
    assert_eq!(throw(false, true), PLAYER_HEALTH);
}

#[test]
fn nobody_can_wall_themselves_in() {
    for kind in [EnemyKind::Collector, EnemyKind::Runner, EnemyKind::Welder, EnemyKind::Press] {
        let mut world = quiet(1);
        arm(&mut world, at(8.5, 13.5));
        for (dx, dy) in (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (dx, dy))) {
            if (dx, dy) != (0, 0) {
                let tile = Tile::new(8, 13).unwrap().offset(dx, dy).unwrap();
                put_item(&mut world, PropKind::Barricade, (tile.x(), tile.y()));
            }
        }
        put(&mut world, kind, at(0.5, 16.5));
        assert!(is_hit_within(&mut world, 40 * TICK_RATE), "{kind:?}");
    }
}

#[test]
fn machines_prefer_a_short_detour_and_reach_players_from_every_gate() {
    let mut world = quiet(1);
    arm(&mut world, at(5.5, 9.5));
    put_item(&mut world, PropKind::Barricade, (8, 9));
    put(&mut world, EnemyKind::Runner, at(12.5, 9.5));
    wait(&mut world, 200);
    assert_eq!(world.items[0].health, 200);
    assert!(me(&world).health < 100);

    for layout in Layout::ALL {
        for &(x, y) in layout.gates() {
            for id in 0..MAX_PLAYERS as u8 {
                let mut world = quiet(1);
                world.layout = layout;
                world.rebuild_obstacles();
                let place = start(PlayerId(id), layout);
                world.players.get_mut(&ME).unwrap().state.position = place;
                put(&mut world, EnemyKind::Runner, Tile::new(x, y).unwrap().center());
                assert!(is_hit_within(&mut world, 20 * TICK_RATE), "{layout:?} {x} {y} {id}");
            }
        }
    }
}

#[test]
fn a_press_crushes_a_barricade_at_once() {
    let mut world = quiet(1);
    arm(&mut world, at(5.5, 9.5));
    for y in 0..GRID_HEIGHT {
        put_item(&mut world, PropKind::Barricade, (8, y));
    }
    let before = world.items.len();
    put(&mut world, EnemyKind::Press, at(9.6, 9.5));
    wait(&mut world, 60);
    assert_eq!(world.items.len(), before - 1);
}

#[test]
fn machines_spread_out() {
    let mut world = quiet(1);
    arm(&mut world, at(5.5, 9.5));
    for _ in 0..10 {
        put(&mut world, EnemyKind::Collector, at(25.5, 9.5));
    }
    wait(&mut world, 300);
    let machines = &world.machines;
    let close = machines
        .iter()
        .flat_map(|a| machines.iter().map(move |b| (a, b)))
        .filter(|(a, b)| a.id < b.id && a.position.distance(b.position) < 0.2)
        .count();
    assert!(close < 5, "{close} Paare liegen aufeinander");
}

#[test]
fn events_repeat_for_a_while_with_rising_numbers() {
    let mut world = quiet(1);
    arm(&mut world, at(5.5, 9.5));
    shoot(&mut world, Weapon::Riveter, RIGHT);
    let first = world.state().events;
    assert_eq!(first.len(), 1);
    wait(&mut world, u32::from(EVENT_TICKS) - 1);
    assert_eq!(world.state().events, first);
    world.advance();
    assert_eq!(world.state().events.len(), 0);
    wait(&mut world, 20);
    shoot(&mut world, Weapon::Riveter, RIGHT);
    assert_eq!(world.state().events[0].number, first[0].number + 1);
}

fn assert_valid(world: &World) {
    let state = world.state();
    assert!(state.enemies.len() <= MAX_ENEMIES && state.props.len() <= MAX_PROPS);
    assert!(state.sparks.len() <= MAX_SPARKS && state.crates.len() <= MAX_CRATES);
    assert!(state.strikes.len() <= MAX_STRIKES && state.is_plausible());
    assert!(state.events.len() <= MAX_EVENTS && state.players.len() <= MAX_PLAYERS);
    let inside = |position: Position| {
        let half = PLAYER_SIZE / 2.0 - 1e-3;
        position.x >= half
            && position.y >= half
            && position.x <= f32::from(GRID_WIDTH) - half
            && position.y <= f32::from(GRID_HEIGHT) - half
            && !world.layout.is_wall(Tile::containing(position))
    };
    assert!(state.players.iter().all(|player| inside(player.position)));
    assert!(world.machines.iter().all(|machine| inside(machine.position)));
    assert!(world.machines.iter().all(|machine| machine.health > 0.0));
    assert_eq!(world.obstacles, state.obstacles());
}

/// Zwei Minuten mit Spielern, die auf die nächste Maschine schießen, vor ihr weglaufen
/// und ab und zu etwas hinstellen. Liefert die beste Welle.
fn play(seed: u64, players: usize) -> u16 {
    let mut world = World::new(seed);
    let mut rng = Rng::new(seed + 100);
    for _ in 0..players {
        world.spawn().unwrap();
    }
    let mut best = 0;
    for tick in 0..120 * TICK_RATE {
        for state in world.state().players {
            let here = state.position;
            let near = world
                .machines
                .iter()
                .map(|machine| machine.position)
                .min_by(|a, b| here.distance(*a).total_cmp(&here.distance(*b)));
            let target = near.unwrap_or(at(16.0, 9.0));
            let (dx, dy) = (target.x - here.x, target.y - here.y);
            let away = if here.distance(target) < 3.0 { -1.0 } else { 0.4 };
            let wobble = (rng.draw() % 200) as f32 / 100.0 - 1.0;
            let weapon = Weapon::ALL[(tick / 90) as usize % 7].min(state.unlocked);
            let input = Input::towards(dx * away + wobble, dy * away - wobble)
                .aiming(dy.atan2(dx))
                .holding(weapon)
                .acting(match rng.draw() % 60 {
                    _ if near.is_none() => Action::Choose(0),
                    0 => Action::Throw,
                    1 => Action::Place,
                    _ => Action::Fire,
                });
            world.apply(state.id, input);
        }
        world.advance();
        if tick % 7 == 0 {
            assert_valid(&world);
        }
        best = best.max(world.wave);
    }
    best
}

#[test]
fn long_games_stay_valid_and_make_progress() {
    const GAMES: u64 = 4;
    std::thread::scope(|scope| {
        for players in [1, MAX_PLAYERS] {
            let games: Vec<_> =
                (0..GAMES).map(|seed| scope.spawn(move || play(seed, players))).collect();
            let waves: u64 = games.into_iter().map(|game| u64::from(game.join().unwrap())).sum();
            assert!(waves > 2 * GAMES, "{players} Spieler kommen voran");
        }
    });
}

#[test]
fn a_full_step_is_cheap() {
    let mut world = world(MAX_PLAYERS);
    world.wave = 61;
    let steps = 60;
    let batch = |world: &mut World| {
        let begin = Instant::now();
        for tick in 0..steps {
            for id in (0..MAX_PLAYERS as u8).map(PlayerId) {
                world.players.get_mut(&id).unwrap().state.health = PLAYER_HEALTH;
                let turn = (tick / 40 + u32::from(id.0)) as f32;
                world.apply(
                    id,
                    Input::towards(turn.cos(), turn.sin()).aiming(turn).acting(Action::Fire),
                );
            }
            world.advance();
            world.state();
        }
        begin.elapsed() / steps
    };
    while world.machines.len() < MAX_ENEMIES {
        batch(&mut world);
    }
    // Der schnellste Durchgang zählt: Andere Programme können ihn nur verlangsamen.
    let best = (0..10).map(|_| batch(&mut world)).min().unwrap();
    assert!(best.as_secs_f32() < TICK_SECONDS / 2.0, "{best:?}");
}

#[test]
fn placing_works_between_two_shots_but_only_once_per_click() {
    let mut world = quiet(1);
    arm(&mut world, at(13.5, 9.5));
    shoot(&mut world, Weapon::Launcher, RIGHT);
    // So sendet das Programm einen Rechtsklick: einige Schritte hintereinander.
    for _ in 0..6 {
        world.advance();
        shoot(&mut world, Weapon::Barricade, std::f32::consts::PI);
    }
    assert_eq!(world.items.len(), 1);
}

#[test]
fn prediction_follows_the_real_world() {
    use std::sync::Arc;

    use crate::{InputQueue, Predictor, Snapshot, TICKS_PER_SNAPSHOT};

    let mut world = quiet(1);
    arm(&mut world, at(13.5, 9.5));
    world.players.get_mut(&ME).unwrap().state.upgrades.raise(Upgrade::Speed);
    let (mut predictor, mut queue) = (Predictor::default(), InputQueue::default());
    let mut in_flight = std::collections::VecDeque::new();
    let (mut placed, mut farthest) = (0, 0.0f32);
    for tick in 1..=1500u32 {
        // Kreuz und quer, dabei werden Barrikaden in den Weg gestellt.
        let turn = (tick / 23) as f32 * 2.4;
        let input = if tick < 1400 {
            Input::towards(turn.cos(), turn.sin())
                .aiming(turn)
                .holding(Weapon::Barricade)
                .acting(if tick % 90 == 0 { Action::Fire } else { Action::Idle })
        } else {
            Input::default()
        };
        in_flight.push_back(predictor.advance(input, 0.5));
        // 6 Schritte Verzögerung, jedes vierte Paket geht verloren.
        if in_flight.len() > 6 {
            let packet = in_flight.pop_front().unwrap();
            if tick % 4 != 0 {
                queue.push(&packet);
            }
        }
        queue.take_for_tick().for_each(|input| world.apply(ME, input));
        world.advance();
        placed = placed.max(world.items.len());
        farthest = farthest.max(me(&world).position.distance(at(13.5, 9.5)));
        if tick.is_multiple_of(TICKS_PER_SNAPSHOT) {
            let state = Arc::new(world.state());
            let acknowledged_input = queue.last_applied();
            predictor.reconcile(ME, &Snapshot { tick, acknowledged_input, state });
        }
    }
    let (host, shown) = (me(&world).position, predictor.position(0.0).unwrap());
    assert!(placed > 0, "Barrikaden standen im Weg");
    assert!(farthest > 0.5, "unterwegs");
    assert!(host.distance(shown) < 1e-3, "{host:?} {shown:?}");
}

#[test]
fn waves_arrive_faster_with_more_players() {
    assert_eq!(arrival_pause(1, 1), 28);
    assert!(arrival_pause(1, 8) * 4 <= arrival_pause(1, 1));
    assert!(arrival_pause(u16::MAX, MAX_PLAYERS) > 0);
}

#[test]
fn a_new_player_does_not_inherit_what_the_previous_one_placed() {
    let mut world = quiet(2);
    let (stays, leaves) = (ME, PlayerId(1));
    world.items.push(Item::new(Tile::new(8, 9).unwrap(), PropKind::Mine, Some(leaves)));
    world.remove(leaves);
    assert_eq!(world.spawn(), Some(leaves));
    world.players.get_mut(&leaves).unwrap().prepare(Layout::Yard, 1);
    put(&mut world, EnemyKind::Collector, at(8.5, 9.5));
    world.advance();
    assert!(world.machines.is_empty(), "die Mine wirkt weiter");
    let state = world.state();
    assert!([stays, leaves].iter().all(|&id| state.player(id).unwrap().score == 0));
}

#[test]
fn machines_get_around_the_corner_next_to_a_player() {
    let mut world = quiet(1);
    arm(&mut world, at(8.4, 13.3));
    put(&mut world, EnemyKind::Collector, at(6.65, 13.3));
    assert!(is_hit_within(&mut world, 10 * TICK_RATE));
}

#[test]
fn explosions_are_reported_even_among_many_wrecks() {
    let mut world = quiet(1);
    arm(&mut world, at(13.5, 9.5));
    for _ in 0..=MAX_EVENTS {
        put(&mut world, EnemyKind::Collector, at(16.5, 9.5));
    }
    shoot(&mut world, Weapon::Launcher, RIGHT);
    assert!(world.machines.is_empty());
    let events = world.state().events;
    assert_eq!(events.len(), MAX_EVENTS);
    assert!(events.iter().any(|event| matches!(event.kind, EventKind::Explosion { .. })));
}

fn player(world: &mut World, id: PlayerId) -> &mut Player {
    world.players.get_mut(&id).unwrap()
}

fn act(world: &mut World, action: Action) {
    world.apply(ME, Input::default().acting(action));
}

fn grant(world: &mut World, kind: BonusKind) {
    let tile = Tile::containing(me(world).position);
    world.bonus = Some(Bonus { tile, kind });
    world.apply(ME, Input::default());
}

#[test]
fn a_teammate_next_to_a_fallen_player_brings_them_back() {
    let mut world = quiet(2);
    let other = PlayerId(1);
    arm(&mut world, at(5.5, 9.5));
    player(&mut world, other).state.position = at(6.5, 9.5);
    player(&mut world, other).hurt(200);
    wait(&mut world, 60);
    player(&mut world, ME).state.position = at(9.5, 9.5);
    wait(&mut world, 20);
    assert_eq!(world.state().player(other).unwrap().rescue, 40, "schwindet wieder");
    player(&mut world, ME).state.position = at(5.5, 9.5);
    wait(&mut world, u32::from(RESCUE_TICKS) - 41);
    assert!(!world.state().player(other).unwrap().alive());
    world.advance();
    let state = world.state();
    let saved = state.player(other).unwrap();
    assert_eq!((saved.health, saved.rescue, saved.position), (RESCUED_HEALTH, 0, at(6.5, 9.5)));
    assert_eq!(me(&world).rescues, 1);
}

#[test]
fn everyone_takes_one_card_and_the_break_then_ends_early() {
    let mut world = quiet(2);
    world.pending = 0;
    world.advance();
    assert_eq!(world.phase, Phase::Break { ticks_left: CHOICE_TICKS });
    let cards = world.state().offer(ME);
    assert_eq!(cards.len(), 3);
    act(&mut world, Action::Choose(9));
    assert!(!me(&world).chosen, "diese Karte gibt es nicht");
    act(&mut world, Action::Choose(1));
    act(&mut world, Action::Choose(0));
    let levels = Upgrade::ALL.map(|upgrade| me(&world).upgrades.level(upgrade));
    assert_eq!(levels.iter().sum::<u8>(), 1);
    assert_eq!(me(&world).upgrades.level(cards[1]), 1);
    assert_eq!(world.phase, Phase::Break { ticks_left: CHOICE_TICKS });
    let other = PlayerId(1);
    let first = world.state().offer(other)[0];
    world.apply(other, Input::default().acting(Action::Choose(2)));
    assert_eq!(world.phase, Phase::Break { ticks_left: READY_TICKS });
    assert_eq!(world.state().offer(other), []);

    player(&mut world, other).state.chosen = false;
    player(&mut world, other).state.upgrades = Upgrades::default();
    wait(&mut world, u32::from(READY_TICKS));
    assert!(matches!(world.phase, Phase::Wave { .. }));
    let state = world.state();
    assert_eq!(state.player(other).unwrap().upgrades.level(first), 1, "ohne Wahl die erste");
}

#[test]
fn nobody_waits_for_a_player_without_cards() {
    let mut world = quiet(2);
    world.pending = 0;
    for upgrade in Upgrade::ALL {
        for _ in 0..Upgrade::MAX_LEVEL {
            player(&mut world, PlayerId(1)).state.upgrades.raise(upgrade);
        }
    }
    world.advance();
    act(&mut world, Action::Choose(0));
    assert_eq!(world.phase, Phase::Break { ticks_left: READY_TICKS });
}

#[test]
fn upgrades_change_damage_speed_and_armor() {
    let mut world = quiet(1);
    arm(&mut world, at(5.5, 9.5));
    for upgrade in [Upgrade::Damage, Upgrade::Armor, Upgrade::Speed] {
        (0..2).for_each(|_| player(&mut world, ME).state.upgrades.raise(upgrade));
    }
    put(&mut world, EnemyKind::Press, at(8.5, 9.5));
    shoot(&mut world, Weapon::Riveter, RIGHT);
    assert!((world.machines[0].health - (400.0 - 15.0 * 1.3)).abs() < 1e-3);
    player(&mut world, ME).hurt(50);
    assert_eq!(me(&world).health, 60);
    let before = me(&world).position;
    world.apply(ME, Input::towards(-1.0, 0.0));
    let moved = before.distance(me(&world).position);
    assert!((moved - crate::PLAYER_SPEED * 1.12 * TICK_SECONDS).abs() < 1e-4, "{moved}");
}

#[test]
fn the_shredder_warns_before_it_hits() {
    let hit = |x: f32, leaves: bool| {
        let mut world = quiet(1);
        arm(&mut world, at(5.5, 9.5));
        put(&mut world, EnemyKind::Shredder, at(x, 9.5));
        while world.strikes.is_empty() {
            world.advance();
        }
        let boss = world.machines[0].position;
        wait(&mut world, u32::from(strikes::NOTICE_TICKS) - 2);
        assert_eq!(me(&world).health, PLAYER_HEALTH, "erst nach der Ankündigung");
        assert!(world.machines[0].position.distance(boss) < 0.1, "bis dahin steht er");
        if leaves {
            player(&mut world, ME).state.position = at(5.5, 15.5);
        }
        wait(&mut world, 2);
        assert!(world.strikes.is_empty());
        me(&world).health < PLAYER_HEALTH
    };
    for x in [8.5, 14.5] {
        assert!(hit(x, false) && !hit(x, true), "Abstand {x}");
    }
}

#[test]
fn the_shredder_grows_with_wave_and_players() {
    assert_eq!(boss_toughness(5, 1), 1.0);
    assert_eq!(boss_toughness(10, 3), 4.0);
}

#[test]
fn a_carried_turret_comes_first_and_runs_out() {
    let mut world = quiet(1);
    arm(&mut world, at(5.5, 9.5));
    grant(&mut world, BonusKind::Turret);
    assert!(me(&world).turret && world.bonus.is_none());
    grant(&mut world, BonusKind::Turret);
    assert!(world.bonus.is_some(), "mehr als eines trägt niemand");
    world.bonus = None;
    let place = Input::default().holding(Weapon::Barrel).acting(Action::Place);
    for _ in 0..6 {
        world.apply(ME, place);
        world.advance();
    }
    let kinds: Vec<_> = world.items.iter().map(|item| item.kind).collect();
    assert_eq!(kinds, [PropKind::Turret]);
    put(&mut world, EnemyKind::Collector, at(12.5, 9.5));
    wait(&mut world, 60);
    assert!(world.machines.is_empty());
    assert_eq!((me(&world).wrecks, me(&world).turret), (1, false));
    wait(&mut world, 14 * TICK_RATE);
    assert!(world.items.is_empty());
    assert_eq!(world.obstacles, world.state().obstacles());
    world.players.get_mut(&ME).unwrap().place_cooldown = 0;
    world.apply(ME, place);
    assert_eq!(world.items[0].kind, PropKind::Barrel);
}

#[test]
fn blows_shorten_the_life_of_a_turret() {
    let mut world = quiet(1);
    put_item(&mut world, PropKind::Turret, (15, 9));
    let before = world.items[0].health;
    world.demolish(Tile::new(15, 9).unwrap(), 200);
    assert_eq!(world.items[0].health, before - 200);
}

#[test]
fn bombs_rain_on_machines_and_spare_players() {
    let mut world = quiet(1);
    arm(&mut world, at(12.5, 9.5));
    grant(&mut world, BonusKind::Rain);
    assert!(world.bonus.is_some() && world.strikes.is_empty(), "noch keine Ziele");
    put(&mut world, EnemyKind::Press, at(13.5, 9.5));
    world.machines[0].health = 10_000.0;
    world.apply(ME, Input::default());
    assert_eq!(world.strikes.len(), 12);
    // Beide bleiben am Ort und außer Reichweite der Schläge.
    for _ in 0..150 {
        world.machines[0].position = at(13.5, 9.5);
        player(&mut world, ME).state.position = at(11.0, 9.5);
        world.advance();
    }
    assert!(world.strikes.is_empty() && world.machines[0].health < 9_500.0);
    assert_eq!(me(&world).health, PLAYER_HEALTH);
}

#[test]
fn the_nuke_clears_the_field_without_extending_the_streak() {
    let mut world = quiet(1);
    arm(&mut world, at(5.5, 9.5));
    world.players.get_mut(&ME).unwrap().state.streak = 3;
    for x in 12..27 {
        put(&mut world, EnemyKind::Collector, at(f32::from(x as u8) + 0.5, 9.5));
    }
    grant(&mut world, BonusKind::Nuke);
    assert!(world.machines.is_empty());
    let state = me(&world);
    assert_eq!((state.streak, state.wrecks, state.score), (3, 15, 15 * 10 * 3));
    let last = world.state().events.last().map(|event| event.kind);
    assert_eq!(last, Some(EventKind::Bonus { by: ME, kind: BonusKind::Nuke }));
}

#[test]
fn bonuses_come_once_per_wave_from_the_second_on_and_never_nuke_a_boss() {
    let kinds = |wave: u16| -> Vec<_> {
        let mut kinds = Vec::new();
        for _ in 0..200 {
            let mut world = quiet(1);
            world.wave = wave;
            world.rng = Rng::new(kinds.len() as u64 * 7 + 1);
            world.schedule_bonus();
            (0..11 * TICK_RATE).for_each(|_| world.supply());
            assert_eq!(world.bonus_due, None);
            kinds.push(world.bonus.map(|bonus| bonus.kind));
            world.start_break();
            assert_eq!(world.bonus, None);
        }
        kinds
    };
    assert!(kinds(1).iter().all(Option::is_none));
    let nuke = Some(BonusKind::Nuke);
    assert!(kinds(2).iter().all(Option::is_some) && kinds(2).contains(&nuke));
    assert!(!kinds(5).contains(&nuke));
}

#[test]
fn grenades_fly_up_to_a_wall_and_are_limited() {
    let mut world = quiet(1);
    // Mauer im Hof bei (10, 4).
    arm(&mut world, at(8.5, 4.5));
    player(&mut world, ME).state.grenades = 1;
    act(&mut world, Action::Throw);
    act(&mut world, Action::Throw);
    assert_eq!(world.strikes.len(), 1);
    assert_eq!(world.strikes[0].strike.tile, Tile::new(9, 4).unwrap());
    put(&mut world, EnemyKind::Collector, at(9.5, 3.5));
    wait(&mut world, 40);
    assert!(world.machines.is_empty() && world.strikes.is_empty());
    assert_eq!((me(&world).grenades, me(&world).wrecks), (0, 1));
}
