//! Spiele innerhalb einer Gruppe, über echte UDP-Verbindungen.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "Testcode")]

mod common;

use std::time::Duration;

use common::{Device, code, wait_for, wait_match, wait_online};
use lancenter_arena::{Input, InputPacket, Level, PLAYER_SPEED, PlayerId, Position, TICK_RATE};
use lancenter_games::{Board, BoardKind, Move, Side, Status, chess};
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
        Stage::Arena | Stage::Scrapyard => panic!("kein Brettspiel"),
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
    let over = |info: &MatchInfo| board(info).status() == Status::Won(Side::One);
    for group in [&a, &b, &c] {
        let (_, info) = wait_match(group, "Ergebnis", over);
        assert_eq!(info.player(Side::One).unwrap().name.as_str(), "B");
        assert_eq!(info.side(devices[2].id()), None);
    }

    // Revanche: Jetzt beginnt A.
    a.rematch();
    for group in [&a, &b, &c] {
        wait_match(group, "Revanche", |info| board(info).status() == Status::Turn(Side::Two));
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
        wait_match(group, "Aufgabe", |info| board(info).status() == Status::Won(Side::One));
    }

    // In der Revanche spielt B Weiß.
    b.rematch();
    for group in [&a, &b, &c] {
        wait_match(group, "Revanche", |info| board(info).status() == Status::Turn(Side::Two));
    }
    b.play(step((3, 1), (3, 3)));
    turn_is(&a, key, 1);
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
        let (_, state) = std::iter::from_fn(|| group.poll_snapshot())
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
    let (before, _) = position(&mut a, key, me);
    // Platz 1 startet in der Ecke unten rechts; eine Kachel daneben ist immer frei.
    let left = Input::new(false, false, true, false);
    for newest in 1..=12 {
        b.send_input(key.id, InputPacket { newest, inputs: vec![left; newest as usize] });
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
