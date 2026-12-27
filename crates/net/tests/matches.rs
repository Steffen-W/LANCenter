//! Spiele innerhalb einer Gruppe, über echte UDP-Verbindungen.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "Testcode")]

mod common;

use std::time::Duration;

use common::{Device, code, wait_for, wait_match, wait_online};
use lancenter_arena::{Input, InputPacket, Level, PLAYER_SPEED, PlayerId, Position, TICK_RATE};
use lancenter_games::{Board, BoardKind, Ludo, Move, Side, Status, chess, ludo};
use lancenter_net::{GameKind, Group, MatchInfo, MatchKey, Seat, Stage};

const CONNECT_FOUR: GameKind = GameKind::Board(BoardKind::ConnectFour);

/// Gruppe aus so vielen Mitgliedern, wie Geräte übergeben werden.
fn connect<const N: usize>(devices: &[Device; N]) -> [Group; N] {
    let mut groups = vec![devices[0].create()];
    let code = code(&groups[0]);
    groups.extend(devices[1..].iter().map(|device| device.join(&code)));
    for (own, group) in groups.iter().enumerate() {
        let others: Vec<_> =
            (0..N).filter(|&other| other != own).map(|other| devices[other].name).collect();
        wait_online(group, &others);
    }
    groups.try_into().ok().unwrap()
}

fn board(info: &MatchInfo) -> &Board {
    match &info.stage {
        Stage::Board(board) => board,
        Stage::Arena | Stage::Scrapyard | Stage::Derby | Stage::Race => panic!("kein Brettspiel"),
    }
}

fn start(starter: &Group, opponent: &Group) -> MatchKey {
    start_kind(starter, opponent, CONNECT_FOUR)
}

fn start_kind(starter: &Group, opponent: &Group, kind: GameKind) -> MatchKey {
    starter.start_match(kind);
    let me = starter.view().me;
    let (key, _) = wait_for("Ankündigung", || {
        opponent.view().matches.iter().find(|(key, _)| key.starter == me).cloned()
    });
    opponent.join_match(key);
    for group in [starter, opponent] {
        wait_match(group, "beide am Brett", |info| info.id == key.id && info.is_full());
    }
    key
}

/// Zieht, sobald der Stand mit so vielen Zügen angekommen ist.
fn play(group: &Group, key: MatchKey, turn: u16, column: u8) {
    wait_match(group, "am Zug", |info| info.id == key.id && board(info).turn() == turn);
    group.play(Move::ConnectFour { column });
    wait_match(group, "Zug ausgeführt", |info| info.id == key.id && board(info).turn() > turn);
}

fn play_until_first_wins(first: &Group, second: &Group, key: MatchKey) {
    for (turn, column) in (0..).zip([0, 1, 0, 1, 0, 1, 0]) {
        play(if turn % 2 == 0 { first } else { second }, key, turn, column);
    }
}

#[test]
fn games_follow_each_other_without_reconnecting() {
    let devices = ["A", "B", "C"].map(Device::new);
    let [a, b, c] = connect(&devices);
    // Nicht der Ersteller startet, und der Dritte sieht zu.
    let key = start(&b, &a);
    play_until_first_wins(&b, &a, key);
    let over = |info: &MatchInfo| board(info).status() == Some(Status::Won(Side::One));
    for group in [&a, &b, &c] {
        let (_, info) = wait_match(group, "Ergebnis", over);
        assert_eq!(info.player(Side::One).unwrap().name.as_str(), "B");
        assert_eq!(info.side(devices[2].id()), None);
    }

    // Revanche: Jetzt beginnt A.
    a.rematch();
    for group in [&a, &b, &c] {
        wait_match(group, "Revanche", |info| board(info).status() == Some(Status::Turn(Side::Two)));
    }
    play(&a, key, 0, 3);

    // Der Starter hört auf, die Gruppe bleibt.
    b.leave_match();
    for group in [&a, &c] {
        wait_for("Spiel weg", || group.view().matches.is_empty().then_some(()));
    }
    assert_eq!(a.view().playing, None);
    assert!(a.view().notice.as_ref().unwrap().text.contains('B'));
    let key = start(&c, &a);
    play(&c, key, 0, 0);
}

#[test]
fn several_games_run_side_by_side() {
    let devices = ["A", "B", "C", "D"].map(Device::new);
    let [a, b, c, d] = connect(&devices);
    let (first, second) = (start(&a, &b), start(&c, &d));
    play_until_first_wins(&a, &b, first);
    play_until_first_wins(&c, &d, second);
    assert_eq!(a.view().matches.len(), 2);

    // Ein volles Spiel nimmt niemanden mehr auf.
    d.join_match(first);
    wait_for("Absage", || {
        let view = d.view();
        (view.playing.is_none() && view.notice.as_ref()?.text.contains("voll")).then_some(())
    });
}

#[test]
fn spectators_and_wrong_moves_change_nothing() {
    let devices = ["A", "B", "C"].map(Device::new);
    let [a, b, c] = connect(&devices);
    let key = start(&a, &b);
    c.play(Move::ConnectFour { column: 0 });
    a.play(Move::ConnectFour { column: 99 });
    // Doppelklick, bevor der neue Stand da ist.
    a.play(Move::ConnectFour { column: 4 });
    a.play(Move::ConnectFour { column: 4 });
    play(&b, key, 1, 5);
    // Erst jetzt steht für B sicher fest, dass A am Zug ist.
    b.play(Move::ConnectFour { column: 5 });
    std::thread::sleep(Duration::from_millis(200));
    let (_, info) = wait_match(&c, "Spiel", |info| info.id == key.id);
    assert_eq!(board(&info).turn(), 2);
}

#[test]
fn chess_is_played_resigned_and_repeated_with_swapped_colours() {
    let step = |from: (u8, u8), to: (u8, u8)| {
        let square = |(file, rank)| chess::Square::new(file, rank).unwrap();
        let request = chess::Move { from: square(from), to: square(to), promotion: None };
        Move::Chess(chess::Action::Move(request))
    };
    let turn_is = |group: &Group, key: MatchKey, turn: u16| {
        wait_match(group, "Stand", |info| info.id == key.id && board(info).turn() == turn);
    };
    let devices = ["A", "B", "C"].map(Device::new);
    let [a, b, c] = connect(&devices);
    let key = start_kind(&a, &b, GameKind::Board(BoardKind::Chess));

    // Nur der erlaubte Zug dessen, der am Zug ist, zählt, und nur einmal.
    c.play(step((4, 1), (4, 3)));
    b.play(step((4, 6), (4, 4)));
    a.play(step((4, 1), (4, 4)));
    a.play(step((4, 1), (4, 3)));
    a.play(step((4, 1), (4, 3)));
    turn_is(&b, key, 1);
    b.play(step((4, 6), (4, 4)));
    for group in [&a, &b, &c] {
        turn_is(group, key, 2);
    }
    let (_, info) = wait_match(&c, "Spiel", |info| info.id == key.id);
    let Board::Chess(game) = board(&info) else { panic!("kein Schach") };
    assert_eq!(game.last_move().map(|last| last.to), chess::Square::new(4, 4));
    assert_eq!(game.to_move(), chess::Color::White);

    // B gibt auf, obwohl A am Zug ist.
    b.play(Move::Chess(chess::Action::Resign));
    for group in [&a, &b, &c] {
        wait_match(group, "Aufgabe", |info| board(info).status() == Some(Status::Won(Side::One)));
    }

    // In der Revanche spielt B Weiß.
    b.rematch();
    for group in [&a, &b, &c] {
        wait_match(group, "Revanche", |info| board(info).status() == Some(Status::Turn(Side::Two)));
    }
    b.play(step((3, 1), (3, 3)));
    turn_is(&a, key, 1);
}

/// Die laufende Partie des Würfelrennens; `None`, solange sich die Mitspieler sammeln.
fn race(info: &MatchInfo) -> Option<&Ludo> {
    match &info.stage {
        Stage::Board(Board::Ludo(game)) => game.as_ref(),
        _ => None,
    }
}

/// Im Würfelrennen tut, wer am Zug ist, was die Regeln vorschlagen, bis die Bedingung
/// gilt. `players` sind die Mitspieler nach ihrer Nummer; `None` hat aufgehört.
fn race_until(players: &[Option<&Group>], key: MatchKey, done: impl Fn(&Ludo) -> bool) -> Ludo {
    let starter = players[0].unwrap();
    loop {
        let (_, info) = wait_match(starter, "Partie", |info| info.id == key.id);
        let game = race(&info).unwrap().clone();
        let Some(seat) = game.to_move().filter(|_| !done(&game)) else { return game };
        let group = players[game.player(seat).unwrap()].unwrap();
        // Erst handeln, wenn der Stand auch bei dem angekommen ist, der am Zug ist.
        let current = |info: &MatchInfo| info.id == key.id && race(info) == Some(&game);
        wait_match(group, "am Zug", current);
        group.play(Move::Ludo(game.suggest().unwrap()));
        wait_match(starter, "Auftrag ausgeführt", |info| {
            info.id == key.id && race(info).is_some_and(|now| now.step() != game.step())
        });
    }
}

#[test]
fn ludo_gathers_runs_on_without_a_player_and_is_repeated() {
    use ludo::Seat::{One, Three, Two};

    let devices = ["A", "B", "C", "D"].map(Device::new);
    let [a, b, c, d] = connect(&devices);
    let kind = GameKind::Board(BoardKind::Ludo);
    a.start_match(kind);
    let (key, _) = wait_match(&b, "Ankündigung", |info| info.kind() == kind);
    b.join_match(key);
    wait_match(&a, "zwei da", |info| info.players.len() == 2);
    // Nur der Starter beginnt, und vorher wird nicht gewürfelt.
    b.begin_match();
    a.play(Move::Ludo(ludo::Action::Roll));
    c.join_match(key);
    let (_, gathered) = wait_match(&a, "drei da", |info| info.players.len() == 3);
    assert!(race(&gathered).is_none() && !gathered.is_full());
    a.begin_match();
    for group in [&a, &b, &c, &d] {
        let (_, info) = wait_match(group, "Beginn", |info| race(info).is_some());
        assert_eq!(race(&info).unwrap().seats().collect::<Vec<_>>(), [One, Two, Three]);
        assert!(info.is_full());
    }

    // Wer danach kommt, sieht nur zu.
    d.join_match(key);
    wait_for("Absage", || {
        let view = d.view();
        (view.playing.is_none() && view.notice.as_ref()?.text.contains("voll")).then_some(())
    });
    d.play(Move::Ludo(ludo::Action::Roll));
    b.play(Move::Ludo(ludo::Action::Roll));
    let game = race_until(&[Some(&a), Some(&b), Some(&c)], key, |game| game.step() >= 30);
    assert!(game.last_roll().is_some_and(|roll| (1..=6).contains(&roll.value)));

    // Einer geht mitten in der Partie: Die anderen spielen sie zu Ende.
    b.leave_match();
    for group in [&a, &c, &d] {
        let (_, info) = wait_match(group, "ausgestiegen", |info| info.players.len() == 2);
        assert_eq!(race(&info).unwrap().state(Two), ludo::SeatState::Retired);
        assert_eq!(info.seat(devices[1].id()), None);
    }
    assert_eq!(a.view().playing, Some(key));
    let game = race_until(&[Some(&a), None, Some(&c)], key, |_| false);
    assert!(game.is_over());
    assert_eq!(game.ranking().last(), Some(&Two));
    let (_, seen) = wait_match(&d, "Ergebnis", |info| race(info).is_some_and(Ludo::is_over));
    assert_eq!(race(&seen).unwrap().ranking(), game.ranking());

    // Revanche mit denen, die geblieben sind: Sie sitzen sich jetzt gegenüber.
    d.rematch();
    c.rematch();
    for group in [&a, &c, &d] {
        let fresh = |info: &MatchInfo| race(info).is_some_and(|game| game.step() == 0);
        let (_, info) = wait_match(group, "Revanche", fresh);
        assert_eq!(race(&info).unwrap().seats().collect::<Vec<_>>(), [One, Three]);
    }
    race_until(&[Some(&a), Some(&c)], key, |game| game.step() >= 6);

    // Zu zweit gewinnt, wer bleibt; das Spiel selbst endet erst mit dem Starter.
    c.leave_match();
    let over = |info: &MatchInfo| race(info).is_some_and(Ludo::is_over);
    let (_, info) = wait_match(&a, "Ende", over);
    assert_eq!(race(&info).unwrap().ranking(), [One, Three]);
    a.leave_match();
    wait_for("Spiel weg", || d.view().matches.is_empty().then_some(()));
}

#[test]
fn board_game_survives_an_interruption() {
    let devices = ["A", "B"].map(Device::new);
    let [a, b] = connect(&devices);
    let key = start(&a, &b);
    play(&a, key, 0, 0);
    play(&b, key, 1, 1);
    b.interrupt();
    wait_online(&b, &[]);
    // Züge des Starters während der Unterbrechung kommen danach an.
    play(&a, key, 2, 0);
    play(&b, key, 3, 1);
    assert_eq!(b.view().playing, Some(key));
}

#[test]
fn opponent_leaving_ends_only_the_game() {
    let devices = ["A", "B"].map(Device::new);
    let [a, b] = connect(&devices);
    start(&a, &b);
    b.leave_match();
    wait_for("Ende", || a.view().playing.is_none().then_some(()));
    assert_eq!(b.view().playing, None);
    wait_online(&a, &["B"]);

    // Auch wer das Programm schließt, hält niemanden im Spiel fest.
    start(&b, &a);
    drop(b);
    wait_for("Ende", || a.view().playing.is_none().then_some(()));
    assert_eq!(a.view().matches.len(), 0);
}

fn position(group: &mut Group, key: MatchKey, id: PlayerId) -> (Position, u32) {
    wait_for("Spielfigur", || {
        let (_, state) = std::iter::from_fn(|| group.poll_arena_snapshot())
            .filter(|(received, _)| *received == key.id)
            .last()?;
        let player = state.state.player(id)?;
        Some((player.position, state.acknowledged_input))
    })
}

#[test]
fn arena_moves_everyone_and_continues_after_an_interruption() {
    let devices = ["A", "B"].map(Device::new);
    let [mut a, mut b] = connect(&devices);
    a.start_match(GameKind::Arena);
    let (key, _) = wait_match(&b, "Arena", |info| info.kind() == GameKind::Arena);
    b.join_match(key);
    let id = |group: &Group| {
        let (_, info) = wait_match(group, "beide da", |info| info.players.len() == 2);
        info.seat(devices[1].id()).unwrap().id
    };
    let me = id(&b);
    // Vor dem Start läuft niemand los.
    a.begin_match();
    wait_for("Beginn", || {
        std::iter::from_fn(|| b.poll_arena_snapshot())
            .any(|(_, snapshot)| snapshot.state.phase.is_running())
            .then_some(())
    });
    let (before, _) = position(&mut a, key, me);
    // Platz 1 startet in der Ecke unten rechts; eine Kachel daneben ist immer frei.
    let left = Input::new(false, false, true, false);
    for newest in 1..=12 {
        b.send_arena_input(key.id, InputPacket { newest, inputs: vec![left; newest as usize] });
        std::thread::sleep(Duration::from_millis(16));
    }
    wait_for("Bestätigung", || (position(&mut b, key, me).1 == 12).then_some(()));
    let (after, _) = position(&mut a, key, me);
    let walked = 12.0 * PLAYER_SPEED / TICK_RATE as f32;
    assert!((before.x - after.x - walked).abs() < 0.01, "{before:?} -> {after:?}");

    b.interrupt();
    wait_match(&a, "Platz frei", |info| info.players.len() == 1);
    let me = id(&a);
    position(&mut b, key, me);
    assert_eq!(b.view().playing, Some(key));
}

#[test]
fn bots_join_the_arena_at_the_starters_word_only() {
    let devices = ["A", "B"].map(Device::new);
    let [mut a, mut b] = connect(&devices);
    a.start_match(GameKind::Arena);
    let (key, _) = wait_match(&b, "Arena", |info| info.kind() == GameKind::Arena);
    b.join_match(key);
    wait_match(&a, "beide da", |info| info.players.len() == 2);
    b.add_bot(Level::Hard);
    a.add_bot(Level::Easy);
    let bot = [&a, &b].map(|group| {
        let (_, info) = wait_match(group, "Bot da", |info| info.players.len() == 3);
        assert_eq!(info.players[2].bot(), Some(Level::Easy));
        info.players[2].id
    })[0];
    // Für alle ist er eine Figur wie jede andere.
    position(&mut a, key, bot);
    position(&mut b, key, bot);

    // Anfragen eines Mitglieds kommen der Reihe nach an: Sind seine Wünsche wirkungslos
    // geblieben, bis es weg ist, dann bleiben sie es.
    b.remove_bot();
    b.leave_match();
    let (_, info) = wait_match(&a, "Mitspieler weg", |info| info.seat(devices[1].id()).is_none());
    assert_eq!(info.players.iter().filter_map(Seat::bot).collect::<Vec<_>>(), [Level::Easy]);
    a.remove_bot();
    wait_match(&b, "Bot weg", |info| info.players.len() == 1);
}

#[test]
fn scrapyard_moves_everyone_and_continues_after_an_interruption() {
    use lancenter_scrapyard as scrapyard;

    /// Der neueste Zustand mit diesem Platz.
    fn newest(group: &mut Group, key: MatchKey, id: PlayerId) -> scrapyard::Snapshot {
        wait_for("Zustand von Schrottwache", || {
            std::iter::from_fn(|| group.poll_scrapyard_snapshot())
                .filter(|(match_id, _)| *match_id == key.id)
                .map(|(_, snapshot)| snapshot)
                .last()
                .filter(|snapshot| snapshot.state.player(id).is_some())
        })
    }

    let devices = ["A", "B"].map(Device::new);
    let [mut a, mut b] = connect(&devices);
    a.start_match(GameKind::Scrapyard);
    let (key, _) = wait_match(&b, "Schrottwache", |info| info.kind() == GameKind::Scrapyard);
    b.join_match(key);
    let id = |group: &Group| {
        let (_, info) = wait_match(group, "beide da", |info| info.players.len() == 2);
        info.seat(devices[1].id()).unwrap().id
    };
    let me = id(&b);
    let aim = |snapshot: &scrapyard::Snapshot| snapshot.state.player(me).unwrap().aim;
    newest(&mut a, key, me);
    let input = scrapyard::Input::default().aiming(std::f32::consts::FRAC_PI_2);
    for newest in 1..=12 {
        let inputs = vec![input; newest as usize];
        b.send_scrapyard_input(key.id, scrapyard::InputPacket { newest, inputs });
        std::thread::sleep(Duration::from_millis(16));
    }
    let seen = wait_for("Bestätigung", || {
        Some(newest(&mut b, key, me)).filter(|snapshot| snapshot.acknowledged_input == 12)
    });
    assert_eq!((aim(&seen), aim(&newest(&mut a, key, me))), (64, 64));

    b.interrupt();
    wait_match(&a, "Platz frei", |info| info.players.len() == 1);
    let me = id(&a);
    newest(&mut b, key, me);
    assert_eq!(b.view().playing, Some(key));
}

#[test]
fn a_race_sends_everyone_to_the_same_track() {
    let devices = ["A", "B"].map(Device::new);
    let [mut a, mut b] = connect(&devices);
    a.start_match(GameKind::Race);
    let (key, _) = wait_match(&b, "Rennen", |info| info.kind() == GameKind::Race);
    b.join_match(key);
    let layouts = [&mut a, &mut b].map(|group| {
        wait_for("Startaufstellung", || {
            std::iter::from_fn(|| group.poll_derby_snapshot())
                .map(|(_, snapshot)| snapshot.state)
                .find(|state| state.cars.len() == 2)
                .map(|state| state.layout)
        })
    });
    assert!(layouts[0] == layouts[1] && layouts[0].track().is_some(), "{layouts:?}");
}

#[test]
fn derby_moves_everyone_with_bots_and_continues_after_an_interruption() {
    use lancenter_derby as derby;

    /// Der neueste Zustand mit diesem Platz.
    fn newest(group: &mut Group, key: MatchKey, id: PlayerId) -> derby::Snapshot {
        wait_for("Zustand von Blechschaden", || {
            std::iter::from_fn(|| group.poll_derby_snapshot())
                .filter(|(match_id, _)| *match_id == key.id)
                .map(|(_, snapshot)| snapshot)
                .last()
                .filter(|snapshot| snapshot.state.car(id).is_some())
        })
    }

    let devices = ["A", "B"].map(Device::new);
    let [mut a, mut b] = connect(&devices);
    a.start_match(GameKind::Derby);
    let (key, _) = wait_match(&b, "Blechschaden", |info| info.kind() == GameKind::Derby);
    b.join_match(key);
    let id = |group: &Group| {
        let there = |info: &MatchInfo| info.seat(devices[1].id()).is_some();
        let (_, info) = wait_match(group, "beide da", there);
        info.seat(devices[1].id()).unwrap().id
    };
    let me = id(&b);
    a.add_bot(Level::Easy);
    let (_, info) = wait_match(&b, "Bot da", |info| info.players.len() == 3);
    assert_eq!(info.players[2].bot(), Some(Level::Easy));
    newest(&mut b, key, info.players[2].id);

    // Vor dem Start steht das Auto, aber die Wahl des nächsten kommt schon an.
    let class = |snapshot: &derby::Snapshot| snapshot.state.car(me).unwrap().next_class;
    let before = class(&newest(&mut a, key, me));
    let wish = derby::CarClass::ALL.into_iter().find(|&class| class != before).unwrap();
    let input = derby::Input::default().with_class(wish);
    for newest in 1..=12 {
        b.send_derby_input(
            key.id,
            derby::InputPacket { newest, inputs: vec![input; newest as usize] },
        );
        std::thread::sleep(Duration::from_millis(16));
    }
    let seen = wait_for("Bestätigung", || {
        Some(newest(&mut b, key, me)).filter(|snapshot| snapshot.acknowledged_input == 12)
    });
    assert_eq!((class(&seen), class(&newest(&mut a, key, me))), (wish, wish));

    b.interrupt();
    wait_match(&a, "Platz frei", |info| info.players.len() == 2);
    let me = id(&a);
    newest(&mut b, key, me);
    assert_eq!(b.view().playing, Some(key));
}
