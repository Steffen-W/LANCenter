use std::{
    collections::{BTreeSet, VecDeque},
    f32::consts::{FRAC_PI_2, PI},
    sync::Arc,
};

use lancenter_realtime::World as _;

use super::*;
use crate::{
    CHASERS_TICKS, COUNTDOWN_TICKS, FixtureKind, InputQueue, LEAST_CHASE_TICKS, MAX_FIXTURES,
    MAX_PROPS, MAX_STEER, PAUSE_TICKS, Position, Predictor, PropKind, RACE_TICKS, ROUND_TICKS,
    SURVIVOR_POINTS, Side, Snapshot, Spot, WATER_LEVEL, WRECK_POINTS,
    bot::safe_speed,
    contact::{clearance, corners},
    turn_between,
};

const A: PlayerId = PlayerId(0);
const B: PlayerId = PlayerId(1);
const C: PlayerId = PlayerId(2);

/// Startaufstellung mit so vielen Spielern.
fn lined_up(players: usize) -> World {
    let mut world = World::new(5);
    for _ in 0..players {
        world.spawn().unwrap();
    }
    world.begin();
    world
}

/// Laufende Runde ohne Hindernisse. Alle stehen am Start.
fn playing(players: usize) -> World {
    let mut world = lined_up(players);
    world.layout = Layout::Pit;
    world.items.clear();
    world.phase = Phase::Playing { ticks_left: ROUND_TICKS };
    world
}

fn at(x: f32, y: f32) -> Position {
    Position { x, y }
}

/// Stellt ein Auto hin, das in Blickrichtung fährt.
fn put(world: &mut World, id: PlayerId, (x, y): (f32, f32), heading: f32, speed: f32) {
    let mut body = Body::resting(at(x, y), heading);
    body.velocity = (heading.cos() * speed, heading.sin() * speed);
    world.players.get_mut(&id).unwrap().car.body = body;
}

fn put_item(world: &mut World, kind: PropKind, x: f32, y: f32) {
    world.items.push(Item::new(world.items.len() as u8, kind, at(x, y)));
}

fn car(world: &World, id: PlayerId) -> CarState {
    world.players[&id].car
}

fn set_health(world: &mut World, id: PlayerId, health: u8) {
    world.players.get_mut(&id).unwrap().car.health = health;
}

/// Macht ein Auto zum Wrack, an dem niemand verdient.
fn wreck(world: &mut World, id: PlayerId) {
    set_health(world, id, 0);
    world.bury(id);
}

fn wait(world: &mut World, ticks: u32) {
    (0..ticks).for_each(|_| world.advance());
}

/// Alle geben so viele Schritte lang dieselbe Eingabe.
fn drive_all(world: &mut World, input: Input, ticks: u32) {
    for _ in 0..ticks {
        (0..MAX_PLAYERS as u8).for_each(|id| world.apply(PlayerId(id), input));
        world.advance();
    }
}

fn kinds(world: &World) -> Vec<EventKind> {
    world.state().events.iter().map(|event| event.kind).collect()
}

/// A fährt mit diesem Tempo aus Westen auf B zu, das so steht; einen Schritt später hat es
/// gekracht.
fn ram(classes: (CarClass, CarClass), speed: f32, heading: f32) -> World {
    let mut world = playing(3);
    let reach = if heading.sin().abs() > 0.5 { 1.44 } else { 1.89 };
    put(&mut world, A, (14.0, 10.0), 0.0, speed);
    put(&mut world, B, (14.0 + reach, 10.0), heading, 0.0);
    world.players.get_mut(&A).unwrap().car.class = classes.0;
    world.players.get_mut(&B).unwrap().car.class = classes.1;
    world.advance();
    world
}

fn losses(world: &World) -> (u8, u8) {
    (FULL_HEALTH - car(world, A).health, FULL_HEALTH - car(world, B).health)
}

/// Pseudozufälliger Fahrer, der seine Eingabe eine Weile hält.
fn wild(rng: &mut Rng) -> Input {
    let mut any = |low: f32| low + rng.draw() as f32 / u32::MAX as f32 * (1.6 - low);
    let input = Input::new(any(-0.7), any(-1.6));
    input
        .with_nitro(rng.chance(30))
        .with_handbrake(rng.chance(15))
        .with_class(rng.pick(&CarClass::ALL).unwrap())
}

/// Einfacher Verfolger: fährt auf den nächsten Gegner zu und setzt zurück, wenn er festhängt.
fn hunt(state: &State, id: PlayerId, tick: u32) -> Input {
    let class = CarClass::ALL[usize::from(id.0) % CarClass::ALL.len()];
    let own = state.car(id).unwrap().body;
    let rival = state
        .cars
        .iter()
        .filter(|car| car.id != id && car.drives())
        .map(|car| car.body.coasting(12.0).position)
        .min_by(|a, b| own.position.distance(*a).total_cmp(&own.position.distance(*b)));
    let Some(rival) = rival else { return Input::default().with_class(class) };
    let (dx, dy) = (rival.x - own.position.x, rival.y - own.position.y);
    let turn = crate::body::turn_between(own.heading, dy.atan2(dx));
    if (tick + u32::from(id.0) * 40) % 200 < 45 {
        return Input::new(-1.0, -turn).with_class(class);
    }
    Input::new(1.0, turn * 2.0).with_nitro(turn.abs() < 0.2).with_class(class)
}

#[test]
fn a_nudge_does_not_protect_from_the_hit_after_it() {
    let medium = (CarClass::Medium, CarClass::Medium);
    let clean = losses(&ram(medium, 13.0, FRAC_PI_2)).1;
    let mut world = ram(medium, 3.1, FRAC_PI_2);
    assert_eq!(losses(&world), (0, 0));
    assert!(!world.settled.is_empty(), "der Schubser zählt als Stoß");
    put(&mut world, A, (14.0, 10.0), 0.0, 13.0);
    put(&mut world, B, (15.44, 10.0), FRAC_PI_2, 0.0);
    world.advance();
    assert_eq!(losses(&world).1, clean);
    // Derselbe Treffer gleich noch einmal zählt dagegen nicht.
    put(&mut world, A, (14.0, 10.0), 0.0, 13.0);
    put(&mut world, B, (15.44, 10.0), FRAC_PI_2, 0.0);
    world.advance();
    assert_eq!(losses(&world).1, clean);
}

#[test]
fn a_full_hit_in_the_side_costs_a_third_and_the_attacker_little() {
    let medium = (CarClass::Medium, CarClass::Medium);
    let world = ram(medium, 10.5, FRAC_PI_2);
    let (own, foreign) = losses(&world);
    assert!((20..=35).contains(&foreign), "{foreign}");
    assert!(own * 4 < foreign, "{own} gegen {foreign}");
    assert_eq!((car(&world, A).points, car(&world, B).points), (u16::from(foreign), 0));
    assert!(car(&world, A).nitro > START_NITRO as u8);
    // Verbeult ist, was sich berührt hat: B schaut nach unten, A kam von rechts.
    assert!(car(&world, B).dents.right > 100 && car(&world, B).dents.front == 0);
    assert!(car(&world, A).dents.front > 0);
    let Some(EventKind::Hit { by, victim, side, damage, .. }) = kinds(&world).first().copied()
    else {
        panic!("{:?}", kinds(&world))
    };
    assert_eq!((by, victim, side, damage), (A, B, Side::Right, foreign));

    // Heck schlechter als Bug: von vorn getroffen kostet es das Opfer wenig.
    let (_, rear) = losses(&ram(medium, 10.5, 0.0));
    let (_, front) = losses(&ram(medium, 10.5, PI));
    assert!(foreign >= rear && rear > front * 3, "{foreign} {rear} {front}");
}

#[test]
fn mass_and_armor_decide_what_a_hit_costs() {
    use CarClass::{Heavy, Light, Medium};
    let cost = |attacker, victim| losses(&ram((attacker, victim), 9.5, FRAC_PI_2)).1;
    assert!(cost(Heavy, Medium) > cost(Medium, Medium));
    assert!(cost(Medium, Medium) > cost(Light, Medium));
    assert!(cost(Medium, Light) > cost(Medium, Medium));
    assert!(cost(Medium, Medium) > cost(Medium, Heavy));
    assert!(cost(Heavy, Light) < 50 && cost(Light, Heavy) > 8);
}

#[test]
fn pushing_is_free() {
    let mut world = playing(3);
    put(&mut world, A, (8.0, 10.0), 0.0, 0.0);
    put(&mut world, B, (9.5, 10.0), FRAC_PI_2, 0.0);
    put(&mut world, C, (4.0, 16.0), 0.0, 0.0);
    for _ in 0..150 {
        world.apply(A, Input::new(1.0, 0.0));
        world.apply(B, Input::default());
        world.advance();
    }
    assert_eq!(losses(&world), (0, 0));
    assert!(car(&world, B).body.position.x > 11.0, "geschoben wird trotzdem");
}

#[test]
fn one_collision_counts_only_once() {
    let mut world = ram((CarClass::Heavy, CarClass::Light), 10.0, FRAC_PI_2);
    let after = losses(&world);
    for _ in 0..15 {
        // Noch einmal mit vollem Tempo, bevor die Sperrzeit um ist.
        let place = car(&world, B).body.position;
        put(&mut world, A, (place.x - 1.4, place.y), 0.0, 10.0);
        put(&mut world, B, (place.x, place.y), FRAC_PI_2, 0.0);
        world.advance();
    }
    assert_eq!(losses(&world), after);
}

#[test]
fn head_on_both_score_and_the_heavier_one_wins_out() {
    let mut world = playing(2);
    put(&mut world, A, (14.0, 10.0), 0.0, 10.0);
    put(&mut world, B, (15.89, 10.0), PI, 10.0);
    world.players.get_mut(&A).unwrap().car.class = CarClass::Heavy;
    world.players.get_mut(&B).unwrap().car.class = CarClass::Light;
    world.advance();
    let (heavy, light) = losses(&world);
    assert!(heavy > 0 && light > heavy, "{heavy} {light}");
    assert_eq!(car(&world, A).points, u16::from(light));
    assert_eq!(car(&world, B).points, u16::from(heavy));
}

#[test]
fn wrecks_belong_to_the_last_one_who_hit() {
    // Direkt.
    let mut world = playing(3);
    set_health(&mut world, B, 5);
    put(&mut world, A, (14.0, 10.0), 0.0, 10.0);
    put(&mut world, B, (15.44, 10.0), FRAC_PI_2, 0.0);
    world.advance();
    assert!(!car(&world, B).drives());
    assert_eq!((car(&world, A).points, car(&world, A).wrecks), (5 + WRECK_POINTS, 1));
    assert!(kinds(&world).contains(&EventKind::Wrecked { victim: B, by: Some(A) }));
    assert!(matches!(world.phase, Phase::Playing { .. }), "zwei fahren noch");

    // Kurz danach an der Wand: immer noch A. Viel später: niemand.
    for (pause, by) in [(60, Some(A)), (240, None)] {
        let mut world = ram((CarClass::Medium, CarClass::Medium), 10.0, FRAC_PI_2);
        put(&mut world, A, (4.0, 16.0), 0.0, 0.0);
        put(&mut world, B, (20.0, 10.0), FRAC_PI_2, 0.0);
        let before = car(&world, A).points;
        wait(&mut world, pause);
        set_health(&mut world, B, 1);
        put(&mut world, B, (31.0, 10.0), 0.0, 14.0);
        world.apply(B, Input::default());
        world.advance();
        assert!(!car(&world, B).drives());
        assert!(kinds(&world).contains(&EventKind::Wrecked { victim: B, by }), "{pause}");
        let bonus = if by.is_some() { WRECK_POINTS } else { 0 };
        assert_eq!(car(&world, A).points, before + bonus);
    }
}

#[test]
fn walls_only_hurt_at_high_speed_and_bring_no_points() {
    let crash = |speed| {
        let mut world = playing(2);
        put(&mut world, A, (31.0, 10.0), 0.0, speed);
        world.apply(A, Input::default());
        world.advance();
        assert!(matches!(kinds(&world)[..], [EventKind::Bump { .. }]), "{:?}", kinds(&world));
        assert_eq!((car(&world, A).points, car(&world, B).points), (0, 0));
        losses(&world).0
    };
    assert_eq!(crash(6.0), 0);
    let hard = crash(15.0);
    assert!((5..15).contains(&hard), "{hard}");
}

#[test]
fn wrecks_stay_in_the_way_but_can_be_pushed() {
    let mut world = playing(3);
    wreck(&mut world, B);
    put(&mut world, C, (4.0, 16.0), 0.0, 0.0);
    put(&mut world, A, (10.0, 10.0), 0.0, 0.0);
    put(&mut world, B, (13.0, 10.0), FRAC_PI_2, 0.0);
    for _ in 0..120 {
        world.apply(A, Input::new(1.0, 0.0));
        world.advance();
    }
    assert!(car(&world, B).body.position.x > 13.5, "{:?}", car(&world, B).body);
    assert_eq!(car(&world, A).points, 0, "an einem Wrack verdient niemand");
    world.players.get_mut(&A).unwrap().input = Input::default();
    wait(&mut world, 200);
    assert!(car(&world, B).body.speed() < 1e-6);
}

#[test]
fn crates_break_tyres_slide_and_barrels_need_a_hard_hit() {
    let hit = |kind: PropKind, speed| {
        let mut world = playing(2);
        put(&mut world, A, (14.0, 10.0), 0.0, speed);
        put_item(&mut world, kind, 14.94 + kind.radius(), 10.0);
        world.advance();
        world
    };
    let crate_hit = hit(PropKind::Crate, 6.0);
    assert!(crate_hit.items.is_empty());
    assert!(matches!(kinds(&crate_hit)[..], [EventKind::Broken { .. }]));
    assert_eq!(hit(PropKind::Crate, 2.0).items.len(), 1);

    let mut tyres = hit(PropKind::Tyres, 8.0);
    assert!(car(&tyres, A).body.speed() < 7.0, "Reifen bremsen");
    wait(&mut tyres, 200);
    let stack = tyres.items[0].body;
    assert!(stack.position.x > 16.5 && stack.speed() < 1e-6, "{stack:?}");
    assert_eq!(losses(&tyres), (0, 0));

    let mut rolling = hit(PropKind::Barrel, 4.0);
    wait(&mut rolling, 30);
    assert!(rolling.items[0].body.position.x > 16.5, "rollt nur weg");
    let blown = hit(PropKind::Barrel, 9.0);
    assert!(blown.items.is_empty());
    assert!(matches!(kinds(&blown)[0], EventKind::Explosion { .. }));
    let damage = losses(&blown).0;
    assert!((20..=30).contains(&damage), "{damage}");
    assert!(car(&blown, A).body.forward_speed() < 3.0, "zurückgeworfen");
    assert_eq!((car(&blown, A).points, car(&blown, B).points), (0, 0));
}

#[test]
fn barrels_go_off_in_a_chain_and_pay_the_one_who_started_it() {
    let mut world = playing(3);
    put(&mut world, A, (8.0, 10.0), 0.0, 9.0);
    for x in [9.3, 11.3, 13.3, 15.3] {
        put_item(&mut world, PropKind::Barrel, x, 10.0);
    }
    put_item(&mut world, PropKind::Crate, 15.0, 11.2);
    put(&mut world, B, (17.0, 10.0), FRAC_PI_2, 0.0);
    put(&mut world, C, (4.0, 16.0), 0.0, 0.0);
    set_health(&mut world, B, 8);
    world.advance();
    assert_eq!(world.items.len(), 4, "die Kette braucht einen Moment");
    assert!(car(&world, B).drives());
    wait(&mut world, 60);
    assert!(world.items.is_empty(), "{:?}", world.items);
    assert!(!car(&world, B).drives());
    assert_eq!((car(&world, A).points, car(&world, A).wrecks), (8 + WRECK_POINTS, 1));
    assert_eq!(car(&world, B).points, 0);
}

#[test]
fn a_chain_hurts_much_less_than_its_barrels_one_by_one() {
    let mut world = playing(3);
    put(&mut world, B, (14.0, 10.0), FRAC_PI_2, 0.0);
    for x in [12.6, 15.4] {
        put_item(&mut world, PropKind::Barrel, x, 10.0);
        put_item(&mut world, PropKind::Barrel, x, 11.0);
    }
    for item in &mut world.items {
        item.spent = true;
    }
    world.advance();
    assert_eq!(world.items.len(), 0);
    let lost = losses(&world).1;
    assert!((25..=50).contains(&lost), "{lost}");
}

#[test]
fn whoever_shoves_someone_into_a_barrel_gets_the_credit() {
    let mut world = playing(3);
    put_item(&mut world, PropKind::Barrel, 16.0, 10.0);
    put(&mut world, B, (14.6, 10.0), 0.0, 9.0);
    put(&mut world, C, (4.0, 16.0), 0.0, 0.0);
    world.players.get_mut(&B).unwrap().blame = Some((A, damage::BLAME_TICKS));
    for _ in 0..10 {
        world.apply(B, Input::new(1.0, 0.0));
        world.advance();
    }
    assert!(world.items.is_empty());
    assert_eq!(car(&world, A).points, u16::from(losses(&world).1));
    assert!(car(&world, A).points > 15);
}

#[test]
fn every_set_up_leaves_starts_pillars_and_edges_free() {
    let mut seen = BTreeSet::new();
    for seed in 0..150 {
        let mut world = World::new(seed);
        for _ in 0..Layout::ARENAS.len() {
            world.start_round();
            let state = world.state();
            assert!(state.is_plausible() && state.props.len() <= MAX_PROPS);
            let least = if state.layout.site().is_some() { 7 } else { 15 };
            assert!(state.props.len() >= least, "{seed}: {}", state.props.len());
            for kind in PropKind::ALL {
                assert!(state.props.iter().any(|prop| prop.kind == kind), "{seed}: {kind:?}");
            }
            for (index, prop) in state.props.iter().enumerate() {
                let (place, radius) = (prop.spot.position(), prop.kind.radius());
                assert!(clearance(world.layout, place) > radius + 1.0);
                for seat in 0..MAX_PLAYERS {
                    assert!(world.layout.start(seat).position.distance(place) > 2.5 + radius);
                }
                for pillar in state.layout.pillars() {
                    assert!(pillar.position.distance(place) > pillar.radius + radius + 1.0);
                }
                for other in state.props.iter().skip(index + 1) {
                    let gap = other.spot.position().distance(place);
                    assert!(gap > radius + other.kind.radius() - 0.01, "{seed}");
                }
            }
            seen.insert(state.layout.name());
        }
    }
    assert_eq!(seen.len(), Layout::ARENAS.len(), "alle Arenen kommen an die Reihe");
    let set_up = |seed| World::new(seed).state().props;
    assert_eq!(set_up(3), set_up(3));
    assert_ne!(set_up(3), set_up(4));
}

#[test]
fn starts_are_clear_of_walls_pillars_and_each_other() {
    for layout in Layout::ARENAS {
        for seat in 0..MAX_PLAYERS {
            let Body { position, heading, .. } = layout.start(seat);
            let start = Body::resting(position, heading);
            let mut confined = start;
            assert_eq!(confine(&mut confined, Ease::car(1.0, CarClass::Medium), layout), None);
            assert_eq!(confined, start, "{layout:?} {seat}");
            for other in 0..seat {
                assert!(position.distance(layout.start(other).position) > 3.0);
            }
        }
    }
}

#[test]
fn a_crowd_stays_inside_and_nobody_sticks_in_another() {
    for seed in 0..12 {
        let mut world = World::new(seed);
        let mut rng = Rng::new(seed ^ 0xabcd);
        for _ in 0..MAX_PLAYERS {
            world.spawn().unwrap();
        }
        let mut inputs = [Input::default(); MAX_PLAYERS];
        // Seit wie vielen Schritten ein Paar tiefer als nur flüchtig ineinander steckt.
        let mut stuck = [[0_u32; MAX_PLAYERS]; MAX_PLAYERS];
        let mut squeezed = [[0_u32; MAX_PROPS]; MAX_PLAYERS];
        for tick in 0..1800_u32 {
            for (seat, input) in inputs.iter_mut().enumerate() {
                if (tick as usize + seat * 5).is_multiple_of(40) {
                    *input = wild(&mut rng);
                }
                // Manche Eingaben fehlen, andere kommen doppelt.
                for _ in 0..[1, 1, 1, 0, 2][rng.draw() as usize % 5] {
                    world.apply(PlayerId(seat as u8), *input);
                }
            }
            world.advance();
            let state = world.state();
            assert!(state.is_plausible());
            for (index, a) in state.cars.iter().enumerate() {
                for corner in corners(&a.body) {
                    assert!(clearance(world.layout, corner) > -0.05, "{seed}/{tick}: {a:?}");
                }
                for pillar in state.layout.pillars() {
                    let depth = car_touches_round(&a.body, pillar.position, pillar.radius)
                        .map_or(0.0, |touch| touch.depth);
                    assert!(depth < 0.05, "{seed}/{tick}: {depth} im Pfeiler");
                }
                for item in &world.items {
                    let ticks = &mut squeezed[index][usize::from(item.id)];
                    let depth = car_touches_round(&a.body, item.body.position, item.kind.radius())
                        .map_or(0.0, |touch| touch.depth);
                    *ticks = if depth > 0.1 { *ticks + 1 } else { 0 };
                    assert!(*ticks < 20, "{seed}/{tick}: {:?} steckt in {index}", item.kind);
                }
                for (other, b) in state.cars.iter().enumerate().skip(index + 1) {
                    let depth = cars_touch(&a.body, &b.body).map_or(0.0, |touch| touch.depth);
                    assert!(depth < 0.45, "{seed}/{tick}: {depth}");
                    let ticks = &mut stuck[index][other];
                    *ticks = if depth > 0.1 { *ticks + 1 } else { 0 };
                    assert!(*ticks < 20, "{seed}/{tick}: {index} steckt in {other}");
                }
            }
        }
    }
}

#[test]
fn a_pile_against_the_wall_comes_to_rest() {
    let mut world = playing(8);
    for id in 0..8_u8 {
        // Alle auf einem Haufen, die meisten ineinander.
        let (x, y) = (28.0 + f32::from(id % 3), 8.0 + f32::from(id / 3));
        put(&mut world, PlayerId(id), (x, y), f32::from(id), 0.0);
    }
    drive_all(&mut world, Input::default(), 240);
    for (&id, player) in &world.players {
        let body = player.car.body;
        assert!(body.speed() < 0.05 && body.spin.abs() < 0.05, "{id:?}: {body:?}");
        for (&other, rival) in &world.players {
            let touch = cars_touch(&body, &rival.car.body).filter(|_| id != other);
            assert!(touch.is_none_or(|touch| touch.depth < 0.02), "{id:?} {other:?} {touch:?}");
        }
    }
    assert!(world.players.values().all(|player| player.car.health == FULL_HEALTH));
}

#[test]
fn idleness_costs_health_and_pays_nobody() {
    let mut world = playing(3);
    world.players.get_mut(&B).unwrap().blame = Some((A, damage::BLAME_TICKS));
    world.players.get_mut(&A).unwrap().car.patience = FULL_PATIENCE;
    let patience = u32::from(FULL_PATIENCE) * TICK_RATE / 10;
    wait(&mut world, patience - 60);
    assert_eq!(car(&world, B).health, FULL_HEALTH);
    assert!(car(&world, B).idle_warning().is_some());
    wait(&mut world, 60 + 5 * 60);
    let left = car(&world, B).health;
    assert!((70..80).contains(&left), "{left}");
    // Ein Treffer an einem Gegner füllt die Geduld wieder auf.
    put(&mut world, A, (14.0, 10.0), 0.0, 10.0);
    put(&mut world, B, (15.44, 10.0), FRAC_PI_2, 0.0);
    world.advance();
    assert!(car(&world, A).patience >= FULL_PATIENCE - 1);
    assert_eq!(car(&world, B).patience, 0);

    let points = car(&world, A).points;
    set_health(&mut world, B, 1);
    wait(&mut world, 12);
    assert!(!car(&world, B).drives());
    assert!(kinds(&world).contains(&EventKind::Wrecked { victim: B, by: None }));
    assert_eq!((car(&world, A).points, car(&world, A).wrecks), (points, 0));
}

#[test]
fn the_round_ends_with_the_last_one_driving() {
    let mut world = playing(3);
    let round = world.round;
    world.players.get_mut(&B).unwrap().car.points = 80;
    wreck(&mut world, B);
    world.advance();
    assert!(matches!(world.phase, Phase::Playing { .. }));
    wreck(&mut world, A);
    world.advance();
    // C bekommt den Bonus, gewonnen hat trotzdem, wer mehr angerichtet hat.
    assert_eq!(car(&world, C).points, SURVIVOR_POINTS);
    assert_eq!(world.phase, Phase::Over { winner: Some(B), ticks_left: PAUSE_TICKS });
    assert_eq!([A, B, C].map(|id| car(&world, id).wins), [0, 1, 0]);

    // In der Pause zählt nichts mehr.
    put(&mut world, C, (14.0, 10.0), 0.0, 10.0);
    wait(&mut world, u32::from(PAUSE_TICKS) - 1);
    assert_eq!(world.phase, Phase::Over { winner: Some(B), ticks_left: 1 });
    assert_eq!(car(&world, C).points, SURVIVOR_POINTS);
    world.advance();
    let state = world.state();
    assert_eq!((state.phase, state.round), (Phase::Waiting, round + 1));
    assert!(state.cars.iter().all(|car| car.health == FULL_HEALTH && car.points == 0));
    assert_eq!([A, B, C].map(|id| car(&world, id).wins), [0, 1, 0]);
    assert_ne!(state.props, []);
}

#[test]
fn time_ties_and_empty_rounds_are_decided_by_points() {
    let end = |points: [u16; 2]| {
        let mut world = playing(2);
        for (id, points) in [A, B].into_iter().zip(points) {
            world.players.get_mut(&id).unwrap().car.points = points;
        }
        world.phase = Phase::Playing { ticks_left: 2 };
        world.advance();
        assert_eq!(world.phase, Phase::Playing { ticks_left: 1 });
        world.advance();
        assert_eq!([A, B].map(|id| car(&world, id).points), points, "kein Bonus bei Zeitablauf");
        let Phase::Over { winner, .. } = world.phase else { panic!("{:?}", world.phase) };
        winner
    };
    assert_eq!(end([30, 20]), Some(A));
    assert_eq!(end([30, 30]), None);
    assert_eq!(end([0, 0]), None);

    let mut world = playing(2);
    wreck(&mut world, A);
    wreck(&mut world, B);
    world.advance();
    assert_eq!(world.phase, Phase::Over { winner: None, ticks_left: PAUSE_TICKS });
}

#[test]
fn everyone_waits_for_the_countdown() {
    let mut world = lined_up(2);
    let before = world.state();
    assert_eq!(before.phase, Phase::Countdown { ticks_left: COUNTDOWN_TICKS });
    let gas = Input::new(1.0, 1.0).with_nitro(true);
    drive_all(&mut world, gas, u32::from(COUNTDOWN_TICKS) - 1);
    // Nur die Räder lassen sich schon einschlagen.
    for (car, before) in world.state().cars.iter().zip(&before.cars) {
        let body = Body { steer: MAX_STEER, ..before.body };
        assert_eq!(*car, CarState { body, ..*before });
    }
    world.advance();
    assert_eq!(world.phase, Phase::Playing { ticks_left: ROUND_TICKS });
    drive_all(&mut world, gas, 20);
    assert!(car(&world, A).body.speed() > 3.0 && car(&world, A).boosting);
    assert!(car(&world, A).nitro < START_NITRO as u8);
}

#[test]
fn a_round_starts_once_everyone_is_ready() {
    let mut world = World::new(5);
    let ids = [world.spawn().unwrap(), world.spawn().unwrap()];
    let ready = Input::new(1.0, 0.0).with_ready(true);
    // Was noch von vorher unterwegs war, zählt nicht.
    drive_all(&mut world, ready, 30);
    assert_eq!((world.phase, car(&world, A).ready), (Phase::Waiting, false));
    drive_all(&mut world, Input::default(), 1);
    // Einer allein genügt nicht, und wer es sich anders überlegt, hält alle auf.
    for input in [ready, Input::default()] {
        world.apply(ids[0], input);
        world.advance();
        assert_eq!((world.phase, car(&world, A).ready), (Phase::Waiting, input == ready));
    }
    let start = world.layout.start(0).position;
    assert!(car(&world, A).body.position.distance(start) < 3.0, "niemand fährt vorher los");
    drive_all(&mut world, ready, 1);
    assert_eq!(world.phase, Phase::Countdown { ticks_left: COUNTDOWN_TICKS });

    // Auf jemanden, der geht, wartet keiner mehr.
    let mut world = World::new(5);
    let ids: Vec<_> = (0..3).map(|_| world.spawn().unwrap()).collect();
    for input in [Input::default(), ready] {
        ids[1..].iter().for_each(|&id| world.apply(id, input));
        world.advance();
    }
    assert_eq!(world.phase, Phase::Waiting);
    world.remove(ids[0]);
    world.advance();
    assert!(matches!(world.phase, Phase::Countdown { .. }));
}

#[test]
fn an_aborted_round_has_no_winner_and_everyone_waits_again() {
    let mut world = racing(Layout::Eight, 3);
    pass_next_gate(&mut world, B);
    world.abort();
    let state = world.state();
    assert_eq!((state.phase, state.layout), (Phase::Waiting, Layout::Eight));
    assert!(state.cars.iter().all(|car| car.wins == 0 && car.gates == 0 && !car.ready));
    assert_eq!(state.cars.len(), 3);
    // Wer allein fährt oder wartet, hat nichts abzubrechen.
    let round = world.round;
    world.abort();
    assert_eq!(world.round, round);
}

#[test]
fn a_chosen_venue_comes_at_once_or_after_the_round() {
    let mut world = World::race(5);
    world.spawn().unwrap();
    world.choose(Layout::Eight);
    assert_eq!((world.layout, world.phase), (Layout::Eight, Phase::Free));
    world.choose(Layout::Pit);
    assert_eq!(world.layout, Layout::Eight, "keine Arena im Rennen");
    world.spawn().unwrap();
    world.choose(Layout::Needle);
    assert_eq!((world.layout, world.phase), (Layout::Needle, Phase::Waiting));
    world.begin();
    world.choose(Layout::Flyover);
    assert_eq!((world.layout, world.state().next), (Layout::Needle, Layout::Flyover));
    world.start_round();
    assert_eq!((world.layout, world.next), (Layout::Flyover, Layout::Eight), "dann reihum");
    for layout in Layout::ARENAS.into_iter().chain(Layout::TRACKS) {
        assert_eq!(layout.following().preceding(), layout);
        assert_eq!(layout.following().track().is_some(), layout.track().is_some());
    }
}

#[test]
fn alone_a_wreck_is_only_a_short_break() {
    let mut world = lined_up(1);
    assert_eq!(world.phase, Phase::Free);
    let round = world.round;
    let gas = Input::new(1.0, 0.2);
    drive_all(&mut world, gas, 20);
    assert!(car(&world, A).body.speed() > 3.0, "sofort unterwegs");
    wreck(&mut world, A);
    wait(&mut world, 119);
    assert!(!car(&world, A).drives() && world.round == round);
    world.advance();
    assert!(car(&world, A).drives() && world.round == round + 1);
    assert_eq!(car(&world, A).body.position, world.layout.start(0).position);
    assert_eq!(world.phase, Phase::Free);
}

#[test]
fn in_a_round_the_class_changes_at_the_start_only() {
    let light = Input::default().with_class(CarClass::Light);
    let heavy = Input::default().with_class(CarClass::Heavy);
    let classes = |world: &World| (car(world, A).class, car(world, A).next_class);
    // Allein sofort.
    let mut world = lined_up(1);
    world.apply(A, light);
    assert_eq!(classes(&world), (CarClass::Light, CarClass::Light));
    world.apply(A, heavy);
    assert_eq!(classes(&world), (CarClass::Heavy, CarClass::Heavy));
    world.spawn().unwrap();
    assert_eq!(classes(&world), (CarClass::Heavy, CarClass::Heavy));
    // Im Countdown sofort, unterwegs und als Wrack ab der nächsten Runde.
    world.apply(A, light);
    assert_eq!(classes(&world), (CarClass::Light, CarClass::Light));
    world.phase = Phase::Playing { ticks_left: 500 };
    wreck(&mut world, A);
    world.apply(A, heavy);
    assert_eq!(classes(&world), (CarClass::Light, CarClass::Heavy));
    wait(&mut world, u32::from(PAUSE_TICKS) + 1);
    assert_eq!(classes(&world), (CarClass::Heavy, CarClass::Heavy));
}

#[test]
fn alone_a_new_car_arrives_at_once_and_never_inside_something() {
    let light = Input::default().with_class(CarClass::Light);
    let heavy = Input::default().with_class(CarClass::Heavy);
    let mut world = lined_up(1);
    drive_all(&mut world, Input::new(1.0, 0.0), 30);
    set_health(&mut world, A, 40);
    let (round, props) = (world.round, world.state().props);
    world.apply(A, light);
    let fresh = car(&world, A);
    assert_eq!((fresh.class, fresh.health), (CarClass::Light, FULL_HEALTH));
    assert_eq!(fresh.body.position, world.layout.start(0).position);
    assert_eq!((world.phase, world.round, world.state().props), (Phase::Free, round, props));

    // Auch als Wrack. Liegt etwas auf dem Platz, geht es auf einem anderen los.
    wreck(&mut world, A);
    let taken = world.layout.start(0).position;
    world.items.clear();
    put_item(&mut world, PropKind::Tyres, taken.x + 0.3, taken.y);
    world.apply(A, heavy);
    let moved = car(&world, A);
    assert!(moved.drives() && moved.body.position == world.layout.start(1).position, "{moved:?}");
    assert_eq!(world.items.len(), 1);

    // Sind alle Plätze belegt, weicht das Hindernis.
    world.items.clear();
    for seat in 0..MAX_PLAYERS {
        let place = world.layout.start(seat).position;
        put_item(&mut world, PropKind::Barrel, place.x, place.y);
    }
    world.apply(A, light);
    assert_eq!(car(&world, A).body.position, taken);
    assert_eq!(world.items.len(), MAX_PLAYERS - 1);
    wait(&mut world, 200);
    assert!(car(&world, A).drives() && world.round == round);
}

#[test]
fn seats_are_limited_and_reused() {
    let mut world = World::new(1);
    let ids: Vec<_> = (0..MAX_PLAYERS).map(|_| world.spawn().unwrap()).collect();
    assert_eq!(world.spawn(), None);
    world.remove(ids[2]);
    assert_eq!(world.spawn(), Some(ids[2]));
}

#[test]
fn joining_works_in_every_phase() {
    // Der zweite beginnt die erste Runde, im Countdown ist jeder sofort dabei.
    let mut world = lined_up(1);
    let round = world.round;
    world.spawn().unwrap();
    assert_eq!((world.phase, world.round), (Phase::Waiting, round + 1));
    world.begin();
    wait(&mut world, 60);
    let third = world.spawn().unwrap();
    assert!(car(&world, third).present);
    wait(&mut world, u32::from(COUNTDOWN_TICKS));
    assert!(matches!(world.phase, Phase::Playing { .. }));

    // Nachzügler sind für niemanden da: kein Fahren, kein Zusammenstoß, kein Schaden.
    let late = world.spawn().unwrap();
    let waiting = car(&world, late);
    assert!(!waiting.present && !waiting.drives());
    world.apply(late, Input::new(1.0, 0.0));
    world.advance();
    assert_eq!(car(&world, late), waiting);
    for id in [A, B] {
        wreck(&mut world, id);
    }
    world.advance();
    assert!(matches!(world.phase, Phase::Over { winner: Some(PlayerId(2)), .. }));
    let later = world.spawn().unwrap();
    assert!(!car(&world, later).present, "auch in der Pause");
    wait(&mut world, u32::from(PAUSE_TICKS));
    assert!(world.players.values().all(|player| player.car.drives()));
}

#[test]
fn leaving_works_in_every_phase_and_gifts_nothing() {
    // Countdown und laufende Runde: Der Letzte fährt frei weiter.
    let mut world = lined_up(2);
    world.remove(B);
    assert_eq!(world.phase, Phase::Free);
    let mut world = playing(2);
    world.players.get_mut(&A).unwrap().car.points = 40;
    wreck(&mut world, A);
    world.remove(B);
    assert_eq!((world.phase, car(&world, A).points), (Phase::Free, 0));
    wait(&mut world, 120);
    assert!(car(&world, A).drives());

    // Einer von dreien geht: Es zählen die Punkte, der Bonus für den Letzten entfällt.
    let mut world = playing(3);
    world.players.get_mut(&C).unwrap().car.points = 30;
    wreck(&mut world, C);
    world.remove(A);
    assert_eq!(world.phase, Phase::Over { winner: Some(C), ticks_left: PAUSE_TICKS });
    assert_eq!(car(&world, B).points, 0);
    // Geht der Sieger, erbt sein Nachfolger am Platz den Sieg nicht.
    world.remove(C);
    assert_eq!(world.phase, Phase::Over { winner: None, ticks_left: PAUSE_TICKS });
    assert_eq!(world.spawn(), Some(A));

    // Wer nur noch mit einem Wartenden übrig bleibt, hat nichts gewonnen.
    let mut world = playing(2);
    world.players.get_mut(&A).unwrap().car.points = 30;
    world.spawn().unwrap();
    world.remove(B);
    assert_eq!(world.phase, Phase::Over { winner: None, ticks_left: PAUSE_TICKS });
    assert_eq!(car(&world, A).wins, 0);
    wait(&mut world, u32::from(PAUSE_TICKS));
    assert_eq!(world.phase, Phase::Waiting);

    // Unbekannte bleiben ohne Wirkung, und eine leere Welt läuft weiter.
    for id in [A, B, C, PlayerId(200)] {
        world.remove(id);
        world.apply(id, Input::new(1.0, 0.0));
        world.advance();
    }
    assert_eq!(world.state().cars, []);
}

#[test]
fn successors_inherit_no_wrecks() {
    let mut world = playing(4);
    world.players.get_mut(&B).unwrap().blame = Some((A, damage::BLAME_TICKS));
    world.remove(A);
    assert_eq!(world.spawn(), Some(A));
    wreck(&mut world, B);
    assert_eq!((car(&world, A).points, car(&world, A).wrecks), (0, 0));
    assert!(kinds(&world).contains(&EventKind::Wrecked { victim: B, by: None }));
}

#[test]
fn events_repeat_for_a_while_and_bumps_never_push_out_more() {
    let mut world = ram((CarClass::Medium, CarClass::Medium), 10.0, FRAC_PI_2);
    let first = world.state().events[0];
    wait(&mut world, u32::from(EVENT_TICKS) - 1);
    assert_eq!(world.state().events[0], first);
    world.advance();
    assert_eq!(world.state().events, []);

    let bump = EventKind::Bump { at: Spot::new(at(1.0, 1.0)), strength: 9 };
    let blast = EventKind::Explosion { at: Spot::new(at(1.0, 1.0)) };
    (0..30).for_each(|_| world.log.push(bump));
    assert_eq!(world.state().events.len(), MAX_EVENTS);
    (0..MAX_EVENTS).for_each(|_| world.log.push(blast));
    world.log.push(bump);
    assert_eq!(kinds(&world), [blast; MAX_EVENTS]);
    let numbers: Vec<_> = world.state().events.iter().map(|event| event.number).collect();
    assert!(numbers.windows(2).all(|pair| pair[1] == pair[0].wrapping_add(1)), "{numbers:?}");
}

/// Fährt über eine Leitung mit Verzögerung und Verlust. `disturb` ändert vor jedem Schritt
/// die Welt. Liefert den Abstand zwischen Vorhersage und Host je Schritt.
fn over_the_net(world: &mut World, me: PlayerId, mut disturb: impl FnMut(&mut World, u32)) -> f32 {
    let mut predictor = Predictor::default();
    let (mut queue, mut in_flight) = (InputQueue::default(), VecDeque::new());
    for tick in 1..=1500_u32 {
        let turn = tick / 37;
        let input = if tick < 1300 {
            let throttle = [1.0, 1.0, 0.4, -1.0, 1.0][turn as usize % 5];
            let steering = [0.0, 0.7, -1.0, 1.0][turn as usize % 4];
            Input::new(throttle, steering).with_handbrake(turn % 7 == 3).with_nitro(turn % 3 == 0)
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
        disturb(world, tick);
        queue.take_for_tick().for_each(|input| world.apply(me, input));
        world.advance();
        let acknowledged_input = queue.last_applied();
        let snapshot = Snapshot { tick, acknowledged_input, state: Arc::new(world.state()) };
        predictor.reconcile(me, &snapshot);
        let host = car(world, me);
        assert_eq!(predictor.position(0.0).is_some(), host.drives());
    }
    predictor.position(0.0).unwrap().position.distance(car(world, me).body.position)
}

#[test]
fn prediction_matches_host_despite_delay_and_loss() {
    for layout in Layout::ARENAS.into_iter().chain(Layout::TRACKS) {
        let mut world = lined_up(1);
        world.layout = layout;
        world.items.clear();
        let start = car(&world, A).body.position;
        let mut farthest = 0.0_f32;
        let gap = over_the_net(&mut world, A, |world, _| {
            farthest = farthest.max(car(world, A).body.position.distance(start));
        });
        assert!(gap < 1e-2, "{layout:?}: {gap}");
        assert!(farthest > 8.0, "wirklich unterwegs");
    }
}

#[test]
fn prediction_repeats_exactly_what_the_host_does() {
    // Ohne Kontakt muss jeder einzelne Schritt übereinstimmen, auch an Rand und Pfeilern und
    // wenn mal keine und mal zwei Eingaben je Schritt ankommen.
    for layout in Layout::ARENAS.into_iter().chain(Layout::TRACKS) {
        let mut world = lined_up(1);
        world.layout = layout;
        world.items.clear();
        // Zerstörbares ist wie ein Hindernis: Darüber entscheidet der ausrichtende Rechner.
        (0..MAX_FIXTURES).for_each(|number| _ = world.ruins.insert(number));
        let mut body = car(&world, A).body;
        let mut rng = Rng::new(3);
        let (mut input, mut owed) = (Input::default(), 0);
        for tick in 0..4000 {
            if tick % 30 == 0 {
                input = wild(&mut rng).with_class(CarClass::Medium);
            }
            owed += 1;
            for _ in 0..(rng.draw() % 3).min(owed) {
                owed -= 1;
                // Schaden und Nitro kennt die Vorhersage erst aus dem nächsten Zustand.
                let course = world.outline().course(&car(&world, A));
                body = crate::body::step(body, input, course);
                world.apply(A, input);
            }
            world.advance();
            set_health(&mut world, A, FULL_HEALTH);
            assert_eq!(car(&world, A).body, body, "{layout:?} {tick}");
        }
    }
}

#[test]
fn prediction_recovers_from_a_hit() {
    let mut world = playing(2);
    let mut hits = 0;
    let gap = over_the_net(&mut world, A, |world, tick| {
        // Die Runde läuft nicht ab, und niemand scheidet aus.
        world.phase = Phase::Playing { ticks_left: ROUND_TICKS };
        for id in [A, B] {
            set_health(world, id, FULL_HEALTH);
        }
        if tick % 250 == 0 && tick < 1300 {
            let place = car(world, A).body.position;
            let from = if place.x > 16.0 { (place.x - 1.4, 0.0) } else { (place.x + 1.4, PI) };
            let before = car(world, A).body;
            put(world, B, (from.0, place.y), from.1, 12.0);
            world.advance();
            hits += u32::from(car(world, A).body.velocity != before.velocity);
        }
    });
    assert!(hits >= 4, "{hits}");
    assert!(gap < 1e-2, "{gap}");
}

#[test]
fn missing_inputs_pause_briefly_and_then_let_the_car_roll() {
    let mut world = lined_up(1);
    world.items.clear();
    let gas = Input::new(1.0, 0.0);
    drive_all(&mut world, gas, 40);
    let before = car(&world, A).body;
    wait(&mut world, u32::from(MAX_SILENCE) - 1);
    assert_eq!(car(&world, A).body, before, "sie kommen vielleicht noch");
    wait(&mut world, 30);
    let rolling = car(&world, A).body;
    assert!(rolling.position.x > before.position.x + 2.0, "{rolling:?}");
    wait(&mut world, 400);
    assert!(car(&world, A).body.speed() < 1e-6, "und kommt zur Ruhe");
}

#[test]
fn rounds_of_every_size_end_in_reasonable_time() {
    let (mut ticks, mut rounds, mut earned) = (0, 0, 0);
    for players in [4, 6, 8] {
        for seed in 0..6 {
            let mut world = World::new(seed);
            for _ in 0..players {
                world.spawn().unwrap();
            }
            world.begin();
            let mut length = 0;
            loop {
                let state = world.state();
                assert!(state.is_plausible());
                if matches!(state.phase, Phase::Over { .. }) {
                    break;
                }
                for car in &state.cars {
                    world.apply(car.id, hunt(&state, car.id, length));
                }
                world.advance();
                length += 1;
            }
            let points: u16 = world.players.values().map(|player| player.car.points).sum();
            // Diese Fahrer sind schlicht: Manchmal schieben sie sich eine Runde lang nur herum.
            assert!(points > 0, "{players}/{seed}");
            earned += u32::from(points);
            ticks += length;
            rounds += 1;
        }
    }
    let average = ticks / rounds / TICK_RATE;
    assert!((30..120).contains(&average), "{average} s");
    assert!(earned / rounds > 300, "{} Punkte je Runde", earned / rounds);
}

/// Rennen auf dieser Strecke, das gerade beginnt.
fn racing(layout: Layout, players: usize) -> World {
    let mut world = World::race(3);
    while world.layout != layout {
        world.start_round();
    }
    for _ in 0..players {
        world.spawn().unwrap();
    }
    while world.layout != layout {
        world.start_round();
    }
    if players > 1 {
        world.phase = Phase::Playing { ticks_left: RACE_TICKS };
    }
    world
}

/// Setzt ein Auto kurz vor sein nächstes Tor und lässt es hindurchrollen.
fn pass_next_gate(world: &mut World, id: PlayerId) {
    let track = world.layout.track().unwrap();
    let gate = track.next_gate(car(world, id).gates).unwrap();
    let mut body = gate.place(0.0);
    let (x, y) = gate.direction;
    body.position = at(body.position.x - x * 0.1, body.position.y - y * 0.1);
    body.velocity = (x * 9.0, y * 9.0);
    let player = world.players.get_mut(&id).unwrap();
    (player.car.body, player.before) = (body, body.position);
    world.apply(id, Input::new(1.0, 0.0));
    world.advance();
}

#[test]
fn gates_count_only_in_order() {
    let mut world = racing(Layout::Dirt, 2);
    world.items.clear();
    let track = world.layout.track().unwrap();
    pass_next_gate(&mut world, A);
    assert_eq!(car(&world, A).gates, 1);
    // Eine Abkürzung zum übernächsten Tor bringt nichts.
    let skipped = track.gates[3];
    let mut body = skipped.place(0.0);
    body.position.x -= skipped.direction.0 * 0.1;
    body.position.y -= skipped.direction.1 * 0.1;
    body.velocity = (skipped.direction.0 * 9.0, skipped.direction.1 * 9.0);
    let player = world.players.get_mut(&A).unwrap();
    (player.car.body, player.before) = (body, body.position);
    drive_all(&mut world, Input::new(1.0, 0.0), 5);
    assert_eq!(car(&world, A).gates, 1);
    pass_next_gate(&mut world, A);
    assert_eq!(car(&world, A).gates, 2);
    assert_eq!(world.state().ranking(), [A, B]);
}

#[test]
fn the_first_through_all_laps_wins_and_the_others_get_a_little_time() {
    let mut world = racing(Layout::Eight, 3);
    world.items.clear();
    let track = world.layout.track().unwrap();
    for _ in 0..track.goal() {
        pass_next_gate(&mut world, B);
    }
    assert_eq!((car(&world, B).place, track.lap(car(&world, B).gates)), (1, track.laps));
    assert!(matches!(world.phase, Phase::Playing { ticks_left } if ticks_left < CHASERS_TICKS));
    pass_next_gate(&mut world, C);
    // Wer im Ziel ist, fährt weiter und behält seinen Platz.
    pass_next_gate(&mut world, B);
    assert_eq!((car(&world, B).gates, car(&world, B).place), (track.goal() + 1, 1));
    assert_eq!(world.state().ranking(), [B, C, A]);
    for _ in 0..CHASERS_TICKS {
        world.advance();
    }
    assert!(matches!(world.phase, Phase::Over { winner: Some(B), .. }), "{:?}", world.phase);
    assert_eq!(car(&world, B).wins, 1);
    // Die nächste Runde beginnt auf der nächsten Strecke von vorn.
    for _ in 0..PAUSE_TICKS {
        world.advance();
    }
    assert_eq!(
        (world.layout, car(&world, B).gates, car(&world, B).place),
        (Layout::Eight.following(), 0, 0)
    );
}

/// Rennen, in dem B gerade ins Ziel gekommen ist.
fn first_home() -> World {
    let mut world = racing(Layout::Eight, 3);
    world.items.clear();
    for _ in 0..world.layout.track().unwrap().goal() {
        pass_next_gate(&mut world, B);
    }
    assert_eq!(car(&world, B).place, 1);
    world
}

#[test]
fn ten_seconds_after_the_first_the_race_can_be_ended() {
    let mut world = first_home();
    wait(&mut world, u32::from(LEAST_CHASE_TICKS) - 60);
    world.begin();
    assert!(!world.state().can_end() && matches!(world.phase, Phase::Playing { .. }));
    wait(&mut world, 60);
    assert!(world.state().can_end());
    world.begin();
    assert!(matches!(world.phase, Phase::Over { winner: Some(B), .. }), "{:?}", world.phase);
    // Auch wer erst kurz vor dem Zeitlimit ankommt, lässt den anderen ihre Zeit.
    let mut world = racing(Layout::Eight, 2);
    world.items.clear();
    let goal = world.layout.track().unwrap().goal();
    world.players.get_mut(&B).unwrap().car.gates = goal - 1;
    world.phase = Phase::Playing { ticks_left: 60 };
    pass_next_gate(&mut world, B);
    assert!(car(&world, B).place == 1 && !world.state().can_end());
    assert!(
        matches!(world.phase, Phase::Playing { ticks_left } if ticks_left > CHASERS_TICKS - 60)
    );
    // Solange niemand im Ziel ist, geht es nicht.
    let mut world = racing(Layout::Eight, 2);
    world.phase = Phase::Playing { ticks_left: 60 };
    world.begin();
    assert!(matches!(world.phase, Phase::Playing { .. }));
}

#[test]
fn whoever_is_home_can_be_wrecked_and_then_leaves_the_road() {
    let mut world = first_home();
    let there = car(&world, B).body;
    let (x, y) = there.forward();
    let behind = at(there.position.x - 4.0 * x, there.position.y - 4.0 * y);
    set_health(&mut world, B, 5);
    let player = world.players.get_mut(&B).unwrap();
    player.car.body.velocity = (0.0, 0.0);
    put(&mut world, A, (behind.x, behind.y), there.heading, 14.0);
    for _ in 0..60 {
        world.apply(A, Input::new(1.0, 0.0));
        world.advance();
    }
    assert!(car(&world, B).health == 0, "{:?}", car(&world, B));
    wait(&mut world, u32::from(race::REPAIR_TICKS));
    let gone = car(&world, B);
    assert!(!gone.present && gone.place == 1, "{gone:?}");
    assert_eq!(world.state().ranking()[0], B);
    world.phase = Phase::Playing { ticks_left: 1 };
    world.advance();
    assert!(matches!(world.phase, Phase::Over { winner: Some(B), .. }), "{:?}", world.phase);
    world.start_round();
    assert!(car(&world, B).drives());
}

#[test]
fn alone_a_wreck_continues_at_its_last_gate() {
    let mut world = racing(Layout::Needle, 1);
    world.items.clear();
    for _ in 0..4 {
        pass_next_gate(&mut world, A);
    }
    put(&mut world, A, (30.0, 10.0), 0.0, 0.0);
    wreck(&mut world, A);
    assert!(!car(&world, A).drives());
    wait(&mut world, u32::from(race::REPAIR_TICKS) + 1);
    let track = world.layout.track().unwrap();
    let again = car(&world, A);
    assert!(again.drives() && again.health == FULL_HEALTH && again.gates == 4, "{again:?}");
    assert!(again.body.position.distance(track.gates[3].position) < 1.6);
}

#[test]
fn in_a_race_a_wreck_is_out_until_the_next_one() {
    let mut world = racing(Layout::Needle, 3);
    world.items.clear();
    // A führt und scheidet trotzdem hinter allen aus, die noch fahren.
    for _ in 0..3 {
        pass_next_gate(&mut world, A);
    }
    pass_next_gate(&mut world, B);
    wreck(&mut world, A);
    assert!(car(&world, A).present, "erst liegt es noch da");
    wait(&mut world, 3 * u32::from(race::REPAIR_TICKS));
    let out = car(&world, A);
    assert!(!out.present && !out.drives() && out.takes_part(), "{out:?}");
    assert_eq!(world.state().ranking(), [B, C, A]);
    assert!(matches!(world.phase, Phase::Playing { .. }), "die anderen fahren weiter");
    // Sind alle ausgeschieden, wartet niemand auf das Zeitlimit, und niemand gewinnt.
    wreck(&mut world, B);
    wreck(&mut world, C);
    wait(&mut world, 2);
    assert!(matches!(world.phase, Phase::Over { winner: None, .. }), "{:?}", world.phase);
    world.start_round();
    assert!([A, B, C].iter().all(|&id| car(&world, id).drives()));
}

#[test]
fn whoever_is_left_alone_drives_on_even_after_a_wreck() {
    let mut world = racing(Layout::Needle, 2);
    world.items.clear();
    wreck(&mut world, A);
    wait(&mut world, u32::from(race::REPAIR_TICKS) + 1);
    assert!(!car(&world, A).present);
    world.remove(B);
    wait(&mut world, 2);
    assert!(world.phase == Phase::Free && car(&world, A).drives(), "{:?}", car(&world, A));
}

#[test]
fn holding_reset_brings_a_car_back_to_its_last_gate_once() {
    let mut world = racing(Layout::Needle, 2);
    world.items.clear();
    for _ in 0..4 {
        pass_next_gate(&mut world, A);
    }
    set_health(&mut world, A, 40);
    put(&mut world, A, (30.0, 10.0), 0.0, 0.0);
    let gate = world.layout.track().unwrap().gates[3].position;
    let hold = Input::default().with_reset(true);
    let is_back = |world: &World| car(world, A).body.position.distance(gate) < 0.01;
    // Ein kurzer Druck bewirkt nichts.
    drive_all(&mut world, hold, u32::from(race::RESET_TICKS) - 1);
    drive_all(&mut world, Input::default(), 1);
    drive_all(&mut world, hold, u32::from(race::RESET_TICKS) - 1);
    assert!(!is_back(&world));
    drive_all(&mut world, hold, 1);
    assert!(is_back(&world));
    // Der Schaden bleibt, sonst wäre es eine Werkstatt. Auch die Tore zählen weiter.
    assert_eq!((car(&world, A).health, car(&world, A).gates), (40, 4));
    // Wer weiter hält, hängt nicht am Tor fest.
    drive_all(&mut world, hold, 5);
    put(&mut world, A, (30.0, 10.0), 0.0, 0.0);
    drive_all(&mut world, hold, 2 * u32::from(race::RESET_TICKS));
    assert!(!is_back(&world));
}

#[test]
fn before_the_first_gate_everyone_returns_to_the_own_start() {
    let mut world = racing(Layout::Dirt, 2);
    world.items.clear();
    let start = world.start(B).position;
    // Versetzt, ohne dass der Weg dorthin als Fahrt durch das erste Tor zählt.
    let stray = |world: &mut World| {
        put(world, B, (30.0, 10.0), 0.0, 0.0);
        world.players.get_mut(&B).unwrap().before = at(30.0, 10.0);
    };
    stray(&mut world);
    drive_all(&mut world, Input::default().with_reset(true), race::RESET_TICKS.into());
    assert_eq!(car(&world, B).gates, 0);
    assert!(car(&world, B).body.position.distance(start) < 0.01);
}

#[test]
fn in_a_derby_reset_does_nothing() {
    let mut world = playing(2);
    let before = car(&world, A).body.position;
    drive_all(&mut world, Input::default().with_reset(true), 60);
    assert_eq!(car(&world, A).body.position, before);
}

#[test]
fn alone_the_laps_never_end_and_nobody_is_idle() {
    let mut world = racing(Layout::Dirt, 1);
    world.items.clear();
    assert_eq!(world.phase, Phase::Free);
    let gates = world.layout.track().unwrap().gates.len() as u8;
    for _ in 0..u32::from(gates) * 30 {
        pass_next_gate(&mut world, A);
    }
    let me = car(&world, A);
    assert!((1..=gates).contains(&me.gates) && me.place == 0, "{me:?}");
    assert_eq!((world.phase, me.patience), (Phase::Free, FULL_PATIENCE));
}

#[test]
fn whoever_comes_late_starts_at_the_back_of_a_race() {
    let mut world = racing(Layout::Dirt, 2);
    pass_next_gate(&mut world, B);
    let late = world.spawn().unwrap();
    assert!(car(&world, late).drives());
    assert_eq!(world.state().ranking()[0], B);
    // Bleibt nach einem Abschied nur einer, fährt er frei weiter.
    world.remove(A);
    world.remove(late);
    assert_eq!((world.phase, car(&world, B).gates), (Phase::Free, 0));
}

#[test]
fn beside_an_open_road_it_is_slow() {
    let after = |y: f32| {
        let mut world = racing(Layout::Dirt, 1);
        world.items.clear();
        put(&mut world, A, (24.0, y), 0.0, 0.0);
        drive_all(&mut world, Input::new(1.0, 0.0), 60);
        car(&world, A).body.speed()
    };
    assert!(after(5.5) > 1.6 * after(14.0), "{} {}", after(5.5), after(14.0));
}

#[test]
fn a_gate_on_the_bridge_does_not_count_from_below() {
    for (height, counts) in [(0.0, 3), (2.2, 4)] {
        let mut world = racing(Layout::Flyover, 2);
        let gate = Layout::Flyover.track().unwrap().gates[3];
        assert!(gate.height > 2.0);
        let (x, y) = gate.direction;
        let player = world.players.get_mut(&A).unwrap();
        player.car.gates = 3;
        let start = Position { x: gate.position.x - x * 0.2, y: gate.position.y - y * 0.2 };
        player.car.body = Body { height, velocity: (x * 9.0, y * 9.0), ..gate.place(0.0) };
        (player.car.body.position, player.before) = (start, start);
        world.apply(A, Input::new(1.0, 0.0));
        world.apply(A, Input::new(1.0, 0.0));
        world.advance();
        assert_eq!(car(&world, A).gates, counts, "Höhe {height}");
    }
}

#[test]
fn cars_on_and_below_the_bridge_do_not_meet() {
    let mut world = racing(Layout::Flyover, 2);
    let crossing = Layout::Flyover.track().unwrap().marks[11];
    for (id, height) in [(A, 0.0), (B, crossing.height)] {
        let body = Body { height, ..crossing.place(0.0) };
        world.players.get_mut(&id).unwrap().car.body = body;
    }
    wait(&mut world, 10);
    assert_eq!(car(&world, A).body.position, car(&world, B).body.position);
}

#[test]
fn a_hard_hit_in_the_side_lifts_a_car_and_flying_fills_the_tank() {
    let world = ram((CarClass::Heavy, CarClass::Light), 14.0, FRAC_PI_2);
    let (attacker, victim) = (car(&world, A).body, car(&world, B).body);
    assert!(victim.climb > 1.0 && victim.tilting.1.abs() > 1.0, "{victim:?}");
    assert!(attacker.climb <= 0.0, "die Front bleibt unten");

    let mut world = playing(2);
    world.players.get_mut(&A).unwrap().car.body.height = 3.0;
    let before = car(&world, A).nitro;
    drive_all(&mut world, Input::new(1.0, 0.0), 20);
    assert!(car(&world, A).nitro > before);
}

#[test]
fn things_pushed_over_an_edge_fall_down() {
    let mut world = playing(2);
    world.layout = Layout::Hills;
    put_item(&mut world, PropKind::Barrel, 13.0, 5.0);
    let item = &mut world.items[0];
    (item.body.height, item.body.velocity) = (0.5, (6.0, 0.0));
    wait(&mut world, 40);
    let body = world.items[0].body;
    assert!(body.position.x > 14.0 && body.height <= 0.0, "{body:?}");
}

/// Ein Auto dieser Klasse auf der Mitte der leeren Arena.
fn parked(class: CarClass) -> World {
    let mut world = playing(2);
    world.apply(A, Input::default().with_class(class));
    let player = world.players.get_mut(&A).unwrap();
    player.car.class = class;
    put(&mut world, A, (12.0, 10.0), 0.0, 8.0);
    world.players.get_mut(&A).unwrap().car.body.class = class;
    world
}

#[test]
fn long_cars_hit_with_their_whole_length() {
    let hits = |class: CarClass, gap: f32| {
        let mut world = parked(class);
        put(&mut world, B, (12.0 + class.size().0 / 2.0 + 0.5 + gap, 10.0), FRAC_PI_2, 0.0);
        world.advance();
        car(&world, B).body.speed() > 1.0
    };
    for class in CarClass::ALL {
        assert!(hits(class, -0.02) && !hits(class, 0.02), "{class:?}");
    }
}

#[test]
fn the_roller_flattens_what_stops_others() {
    let after = |class: CarClass, kind| {
        let mut world = parked(class);
        put_item(&mut world, kind, 14.0, 10.0);
        let input = Input::new(1.0, 0.0).with_class(class);
        for _ in 0..30 {
            world.apply(A, input);
            world.advance();
        }
        (world.items.len(), car(&world, A).body.speed())
    };
    for kind in [PropKind::Tyres, PropKind::Crate] {
        let (left, speed) = after(CarClass::Roller, kind);
        assert!(left == 0 && speed > 7.0, "{kind:?}: {speed}");
    }
    assert_eq!(after(CarClass::Bus, PropKind::Tyres).0, 1);
    let (left, _) = after(CarClass::Roller, PropKind::Barrel);
    assert_eq!(left, 0, "Fässer gehen auch bei ihr hoch");
}

#[test]
fn every_class_fits_on_every_start_and_gate() {
    for layout in Layout::ARENAS.into_iter().chain(Layout::TRACKS) {
        let starts: Vec<_> = (0..MAX_PLAYERS).map(|slot| layout.start(slot)).collect();
        let gates = layout.track().map_or(&[][..], |track| &track.marks);
        let places = [0.0, -1.5, 1.5];
        let gates = gates.iter().flat_map(|gate| places.map(|aside| gate.place(aside)));
        for class in CarClass::ALL {
            for place in starts.iter().copied().chain(gates.clone()) {
                let mut held = place.of(class);
                let crash = confine(&mut held, Ease::car(1.0, class), layout);
                assert_eq!((crash, held), (None, place.of(class)), "{layout:?} {class:?}");
            }
            for (slot, body) in starts.iter().enumerate() {
                let longest =
                    |other: &Body| cars_touch(&body.of(class), &other.of(CarClass::Truck));
                let near = starts[..slot].iter().position(|other| longest(other).is_some());
                assert_eq!(near, None, "{layout:?} {class:?} {slot}");
            }
        }
    }
}

#[test]
fn a_reset_car_keeps_its_size() {
    let mut world = racing(Layout::Needle, 2);
    world.items.clear();
    world.players.get_mut(&A).unwrap().car.class = CarClass::Bus;
    pass_next_gate(&mut world, A);
    drive_all(&mut world, Input::default().with_reset(true), race::RESET_TICKS.into());
    assert_eq!(car(&world, A).body.class, CarClass::Bus);
}

/// Wie es einem allein auf der Strecke ergeht.
#[derive(Debug, Default)]
struct Drive {
    seconds: f32,
    /// Harte Stöße gegen Leitplanken und Pfeiler.
    crashes: u32,
    /// So weit war es höchstens neben der Fahrbahn.
    astray: f32,
    fastest: f32,
    health: u8,
}

/// Folgt der Fahrbahn bis ins Ziel, mit dauerndem Vollgas oder mit Bremsen vor Kurven.
fn alone_on(layout: Layout, class: CarClass, brakes: bool) -> Drive {
    let track = layout.track().unwrap();
    let mut world = racing(layout, 1);
    world.players.get_mut(&A).unwrap().car.class = class;
    let mut result = Drive { health: 100, ..Drive::default() };
    // Allein zählt das Spiel nach dem Ziel von vorn.
    let mut passed = 0;
    while passed < track.goal() && result.seconds < 150.0 {
        world.items.clear();
        let CarState { body, gates, .. } = car(&world, A);
        let goal = if track.has_missed(gates, body.position) {
            track.next_gate(gates).unwrap().place(0.0).position
        } else {
            track.ahead(gates, body.position, 2.5 + 0.3 * body.speed()).0
        };
        let (dx, dy) = (goal.x - body.position.x, goal.y - body.position.y);
        let turn = turn_between(body.heading, dy.atan2(dx));
        let throttle = if brakes {
            1.5 * (safe_speed(layout, track, gates, &body) - body.speed())
        } else {
            1.0
        };
        world.apply(A, Input::new(throttle, 2.5 * turn - 0.15 * body.spin).with_class(class));
        world.advance();
        let CarState { body: after, gates: now, health, .. } = car(&world, A);
        passed += u8::from(now != gates);
        result.health = result.health.min(health);
        result.seconds += 1.0 / TICK_RATE as f32;
        result.astray = result.astray.max(track.distance(after.position) - track.width / 2.0);
        result.fastest = result.fastest.max(after.speed());
        result.crashes += u32::from(body.speed() - after.speed() > 2.0);
    }
    result
}

#[test]
fn full_throttle_never_wins_a_race() {
    let check = |layout: Layout| {
        // Nur die Walze ist so langsam, dass sie fast überall mit Vollgas durchkommt.
        for class in CarClass::ALL.into_iter().filter(|&class| class != CarClass::Roller) {
            let careful = alone_on(layout, class, true);
            // Streifen darf es die Planke, solange es nichts abbekommt.
            let is_clean = careful.astray < 1.5 && careful.health == 100;
            assert!(is_clean && careful.fastest > 10.5, "{layout:?} {class:?}: {careful:?}");
            let full = alone_on(layout, class, false);
            // Es kostet Zeit oder an den Leitplanken das halbe Auto.
            let is_costly = full.seconds > careful.seconds + 1.0 || full.health < 60;
            assert!(is_costly, "{layout:?} {class:?}: {full:?} {careful:?}");
        }
    };
    // Jede Strecke für sich, damit sie gleichzeitig laufen.
    std::thread::scope(|scope| {
        for layout in Layout::TRACKS {
            scope.spawn(move || check(layout));
        }
    });
}

/// Zahlen zu den Kurven: `cargo test -p lancenter-derby --release -- --ignored --nocapture
/// curve_times`.
#[test]
#[ignore = "Messung, dauert"]
fn curve_times() {
    for layout in Layout::TRACKS {
        for class in CarClass::ALL {
            let [full, careful] = [false, true].map(|brakes| alone_on(layout, class, brakes));
            println!(
                "{layout:?} {class:?}: Vollgas {:.1} s ({} Stöße, {:.1} daneben), gebremst {:.1} s \
                 ({} Stöße, {:.1} daneben, bis {:.1})",
                full.seconds,
                full.crashes,
                full.astray,
                careful.seconds,
                careful.crashes,
                careful.astray,
                careful.fastest,
            );
        }
    }
}

#[test]
fn on_the_road_itself_stands_nothing() {
    for seed in 0..20 {
        let mut world = World::race(seed);
        for _ in 0..Layout::TRACKS.len() {
            world.start_round();
            let track = world.layout.track().unwrap();
            for item in &world.items {
                let room = track.distance(item.body.position) - track.width / 2.0;
                assert!(room > item.kind.radius(), "{:?}: {:?} {room}", world.layout, item.kind);
            }
            assert!(track.is_walled() || world.items.len() > 8, "{:?}", world.layout);
        }
    }
}

/// Zwischen zwei Toren liegt ein langer Weg. Wer dort abkommt, verliert ihn nicht wieder.
#[test]
fn a_reset_leads_to_where_the_car_left_the_road() {
    let mut world = racing(Layout::Dirt, 2);
    world.items.clear();
    pass_next_gate(&mut world, A);
    let track = world.layout.track().unwrap();
    let place = |world: &mut World, body: Body| {
        let player = world.players.get_mut(&A).unwrap();
        (player.car.body, player.before) = (body, body.position);
        drive_all(world, Input::default(), 1);
    };
    place(&mut world, track.marks[2].place(0.5));
    // Weiter vorn, aber neben der Fahrbahn: Das zählt nicht.
    place(&mut world, track.marks[3].place(-5.5));
    drive_all(&mut world, Input::default().with_reset(true), race::RESET_TICKS.into());
    let after = car(&world, A);
    assert!(after.body.position.distance(track.marks[2].position) < 1.6, "{after:?}");
    assert_eq!(after.gates, 1);
}

/// Fährt auf der Seebrücke vom Tor vor der Abkürzung bis zum Tor dahinter, höchstens so schnell.
/// Liefert die Sekunden dafür, oder `None`, wenn das Auto im See landet.
fn across_the_lake(class: CarClass, speed: f32, leaps: bool) -> Option<f32> {
    const BEFORE: u8 = 4;
    let track = Layout::Lake.track().unwrap();
    let mut world = racing(Layout::Lake, 1);
    let start = track.gates[usize::from(BEFORE) - 1].place(0.0);
    let speed = speed.min(class.tuning_on(Layout::Lake).speed);
    let player = world.players.get_mut(&A).unwrap();
    (player.car.class, player.car.gates, player.before) = (class, BEFORE, start.position);
    player.car.body = Body { velocity: (-0.8 * speed, 0.0), ..start.of(class) };
    for tick in 1..1200_u16 {
        world.items.clear();
        let body = car(&world, A).body;
        let goal = if leaps {
            Position { x: body.position.x - 5.0, y: 27.2 }
        } else {
            track.ahead(BEFORE, body.position, 2.5 + 0.3 * body.speed()).0
        };
        let (dx, dy) = (goal.x - body.position.x, goal.y - body.position.y);
        let turn = turn_between(body.heading, dy.atan2(dx));
        // Über die Bühne geht es mit Anlauf, außen herum nur so schnell, wie die Kurve es zulässt.
        let most =
            if leaps { speed } else { speed.min(safe_speed(Layout::Lake, track, BEFORE, &body)) };
        let throttle = 1.5 * (most - body.speed());
        world.apply(A, Input::new(throttle, 2.5 * turn - 0.15 * body.spin).with_class(class));
        world.advance();
        if car(&world, A).body.height < WATER_LEVEL {
            return None;
        }
        if car(&world, A).gates > BEFORE {
            return Some(f32::from(tick) / TICK_RATE as f32);
        }
    }
    None
}

#[test]
fn the_leap_over_the_lake_pays_off_only_for_the_fast() {
    for class in CarClass::ALL {
        let [around, over] = [false, true].map(|leaps| across_the_lake(class, 20.0, leaps));
        let around = around.expect("außen herum kommt jeder an");
        assert!(over.is_some_and(|over| over < around - 0.7), "{class:?}: {over:?} {around}");
        assert_eq!(across_the_lake(class, 7.5, true), None, "{class:?}");
    }
}

#[test]
fn the_chosen_track_stays_when_the_second_driver_joins() {
    let mut world = World::race(1);
    world.spawn();
    world.choose(Layout::Lake);
    world.spawn();
    assert_eq!((world.phase, world.layout), (Phase::Waiting, Layout::Lake));
    assert_eq!(world.next, Layout::Lake.following());
}

#[test]
fn whoever_sinks_into_the_lake_continues_at_the_last_gate() {
    let track = Layout::Lake.track().unwrap();
    let mut world = racing(Layout::Lake, 2);
    world.items.clear();
    let gate = track.gates[3];
    let player = world.players.get_mut(&A).unwrap();
    player.car.gates = 4;
    let middle = Position { x: 63.0, y: 21.5 };
    player.car.body = Body { height: 4.0, ..Body::resting(middle, 0.0) };
    drive_all(&mut world, Input::default(), 60);
    let sunken = car(&world, A).body;
    assert!(sunken.height < WATER_LEVEL && sunken.position.distance(middle) < 1.0, "{sunken:?}");
    drive_all(&mut world, Input::default(), 120);
    let CarState { body, gates, health, .. } = car(&world, A);
    assert!(body.position.distance(gate.position) < 0.1 && body.height > 4.0, "{body:?}");
    assert_eq!((gates, health), (4, 100));
}

#[test]
fn bots_keep_to_the_bridge_without_rails() {
    let mut world = racing(Layout::Lake, 8);
    let mut bots: Vec<_> = (0..8).map(|seed| crate::Bot::new(crate::Level::Hard, seed)).collect();
    let mut sunken = 0;
    while matches!(world.phase, Phase::Playing { .. }) {
        let state = world.state();
        for (bot, car) in bots.iter_mut().zip(&state.cars) {
            world.apply(car.id, bot.step(&state, car.id, car.body));
            sunken += u32::from(car.body.height < WATER_LEVEL);
        }
        world.advance();
    }
    assert!(sunken < 5 * TICK_RATE, "{sunken} Schritte im Wasser");
    assert!(world.state().cars.iter().filter(|car| car.place > 0).count() >= 6);
}

/// Runde auf diesem Schauplatz ohne bewegliche Hindernisse.
fn at_site(layout: Layout, players: usize) -> World {
    let mut world = playing(players);
    world.layout = layout;
    (world.ruins, world.wicks) = Default::default();
    world
}

/// Nummer des ersten Stücks dieser Art und seine Mitte.
fn fixture(layout: Layout, kind: FixtureKind) -> (usize, Position) {
    let fixtures = &layout.site().unwrap().fixtures;
    let number = fixtures.iter().position(|fixture| fixture.kind == kind).unwrap();
    (number, fixtures[number].middle())
}

#[test]
fn glass_breaks_at_speed_and_holds_when_pushed() {
    let (number, pane) = fixture(Layout::Station, FixtureKind::Pane);
    let after = |speed: f32| {
        let mut world = at_site(Layout::Station, 2);
        put(&mut world, A, (pane.x, pane.y - 1.3), FRAC_PI_2, speed);
        wait(&mut world, 30);
        world
    };
    let through = after(9.0);
    assert!(through.state().ruins.contains(number));
    let car_after = car(&through, A);
    assert!(car_after.body.position.y > pane.y && car_after.health == FULL_HEALTH);
    assert!(car_after.nitro > START_NITRO as u8, "Zerstören bringt Nitro");
    let held = after(0.8);
    assert!(!held.state().ruins.contains(number));
    assert!(car(&held, A).body.position.y < pane.y);
}

#[test]
fn a_brick_wall_stops_only_the_slow() {
    let (number, wall) = fixture(Layout::Station, FixtureKind::Wall);
    for (speed, breaks) in [(3.5, false), (9.0, true)] {
        let mut world = at_site(Layout::Station, 2);
        put(&mut world, A, (wall.x - 1.3, wall.y), 0.0, speed);
        wait(&mut world, 30);
        assert_eq!(world.ruins.contains(number), breaks, "{speed}");
        assert_eq!(car(&world, A).body.position.x > wall.x, breaks, "{speed}");
    }
}

#[test]
fn a_pump_blows_up_and_takes_its_neighbours_with_it() {
    let (number, pump) = fixture(Layout::Station, FixtureKind::Pump);
    let mut world = at_site(Layout::Station, 2);
    put(&mut world, A, (pump.x - 1.6, pump.y), 0.0, 9.0);
    // B steht daneben und bekommt etwas ab.
    put(&mut world, B, (pump.x, pump.y - 2.0), 0.0, 0.0);
    let mut blasts = BTreeSet::new();
    for _ in 0..60 {
        world.advance();
        let events = world.state().events;
        let boom = |event: &&Event| matches!(event.kind, EventKind::Explosion { .. });
        blasts.extend(events.iter().filter(boom).map(|event| event.number));
    }
    assert!(world.ruins.contains(number) && blasts.len() >= 2, "{}", blasts.len());
    assert!(car(&world, B).health < FULL_HEALTH && car(&world, A).points > 0);
    assert!(world.wicks.is_empty());
    world.start_round();
    assert_eq!(world.ruins, Ruins::default(), "in der nächsten Runde steht alles wieder");
}

#[test]
fn a_flying_crate_breaks_glass() {
    let (number, pane) = fixture(Layout::Station, FixtureKind::Pane);
    let mut world = at_site(Layout::Station, 1);
    put_item(&mut world, PropKind::Tyres, pane.x, pane.y - 1.0);
    world.items[0].body.velocity = (0.0, 9.0);
    wait(&mut world, 20);
    assert!(world.ruins.contains(number));
}

#[test]
fn ruins_remember_every_number() {
    let mut ruins = Ruins::default();
    for number in (0..MAX_FIXTURES).step_by(3) {
        assert!(ruins.insert(number) && !ruins.insert(number));
    }
    let kept = |number: usize| ruins.contains(number) == number.is_multiple_of(3);
    assert!((0..MAX_FIXTURES).all(kept));
    assert!(ruins.insert(MAX_FIXTURES) && !ruins.contains(MAX_FIXTURES), "mehr gibt es nicht");
}

/// Quer durch das Kaufhaus und das Tanklager geht es schneller, wenn man heil durchkommt.
#[test]
fn shortcuts_through_buildings_pay_off() {
    for (layout, from, to, way) in [
        (
            Layout::City,
            8,
            14,
            vec![(45.5, 12.4), (41.0, 13.9), (35.0, 14.5), (28.5, 13.0), (24.0, 11.0)],
        ),
        (Layout::Refinery, 8, 13, vec![(31.0, 10.8), (22.0, 10.4), (17.5, 9.0)]),
    ] {
        let track = layout.track().unwrap();
        // Tore und Punkte des Wegs sind verschieden gezählt.
        let gate = |node: usize| {
            let at = track.path[node * 8];
            track.gates.iter().position(|gate| gate.position.distance(at) < 0.1).unwrap()
        };
        let time = |points: &[(f32, f32)]| {
            let mut world = racing(layout, 1);
            world.items.clear();
            let player = world.players.get_mut(&A).unwrap();
            player.car.gates = gate(from) as u8;
            let mut body = track.gates[gate(from)].place(0.0);
            body.position =
                track.beside(from as f32 * 8.0 / track.path.len() as f32 - 0.02, 0.0, 0.0);
            let (x, y) = body.forward();
            body.velocity = (x * 9.0, y * 9.0);
            (player.car.body, player.before) = (body, body.position);
            let mut points = points.iter().map(|&(x, y)| at(x, y)).peekable();
            let mut ticks = 0;
            while car(&world, A).gates <= gate(to) as u8 && ticks < 1500 {
                let CarState { body, gates, .. } = car(&world, A);
                let is_through = usize::from(gates) > gate(from);
                points.next_if(|goal| is_through && goal.distance(body.position) < 2.2);
                let along = track.ahead(gates, body.position, 2.5 + 0.3 * body.speed()).0;
                let goal = points.peek().copied().filter(|_| is_through).unwrap_or(along);
                let (dx, dy) = (goal.x - body.position.x, goal.y - body.position.y);
                let turn = turn_between(body.heading, dy.atan2(dx));
                let most = if turn.abs() > 0.2 { 8.0 } else { 14.0 };
                let throttle = 1.5 * (most - body.speed());
                world.apply(A, Input::new(throttle, 2.5 * turn - 0.15 * body.spin));
                world.advance();
                ticks += 1;
            }
            (ticks as f32 / TICK_RATE as f32, car(&world, A).health)
        };
        let ((usual, _), (short, health)) = (time(&[]), time(&way));
        println!("{layout:?}: {usual} s, abgekürzt {short} s, Zustand {health}");
        assert!(short < usual - 0.4 && health > 60, "{layout:?}: {usual} {short} {health}");
    }
}
