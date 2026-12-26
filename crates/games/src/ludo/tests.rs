use super::*;

/// Größe, die der übertragene Stand nie überschreitet; ein Rahmen fasst 32 KiB.
/// Rechnerisch sind es höchstens 48 Byte.
const SIZE_BOUND: usize = 48;
/// So viele Aufträge braucht keine Partie auch nur annähernd.
const STEP_LIMIT: usize = 100_000;

const ONE: Seat = Seat::One;
const TWO: Seat = Seat::Two;
const THREE: Seat = Seat::Three;
const FOUR: Seat = Seat::Four;

/// Alle Figuren im Hof.
const YARDED: [u8; TOKENS] = [YARD; TOKENS];

/// Partie aus einer Stellung in Schritten je Figur; `turn` würfelt als Nächster.
fn setup(players: &[(Seat, [u8; TOKENS])], turn: Seat) -> Ludo {
    let seats: Vec<Seat> = players.iter().map(|&(seat, _)| seat).collect();
    let mut table = Table::new(&seats);
    for &(seat, tokens) in players {
        table.set(seat, Player::Active(tokens));
    }
    let record = Record {
        first: turn,
        table,
        finished: seats.iter().copied().filter(|&seat| table.is_home(seat)).collect(),
        retired: Vec::new(),
        phase: Phase::Roll { seat: turn, attempts: table.attempts(turn) },
        roll: None,
        moved: None,
        change: Change::Start,
        steps: 0,
    };
    Ludo::try_from(record).unwrap()
}

/// Schritte, nach denen eine Figur des Platzes auf diesem Feld des Rundwegs steht.
fn on(seat: Seat, field: u8) -> u8 {
    seat.progress(Place::Ring(field))
}

fn turn(game: &Ludo) -> (Seat, Expected) {
    match game.standing() {
        Standing::Turn { seat, expected } => (seat, expected),
        Standing::Over => panic!("die Partie ist beendet"),
    }
}

fn rolling(seat: Seat, attempts: u8) -> (Seat, Expected) {
    (seat, Expected::Roll { attempts })
}

/// Der Platz am Zug würfelt diese Augenzahl.
fn roll(game: &mut Ludo, die: u8) {
    let seat = game.to_move().unwrap();
    game.play(seat, Action::Roll, die).unwrap();
}

/// Der Platz am Zug zieht diese Figur.
fn advance(game: &mut Ludo, token: u8) {
    let seat = game.to_move().unwrap();
    game.play(seat, Action::Move { token }, 1).unwrap();
}

/// Nummern der Figuren, die nach diesem Wurf ziehen dürfen.
fn movable(game: &Ludo, die: u8) -> Vec<u8> {
    let mut game = game.clone();
    roll(&mut game, die);
    game.legal_moves().map(|candidate| candidate.token).collect()
}

#[track_caller]
fn refused(game: &mut Ludo, seat: Seat, action: Action, die: u8, error: IllegalMove) {
    let before = game.clone();
    assert_eq!(game.play(seat, action, die), Err(error), "{seat:?} {action:?} mit {die}");
    assert_eq!(*game, before, "{seat:?} {action:?} mit {die} hat etwas verändert");
}

#[test]
fn a_game_needs_two_to_four_seats_and_two_sit_opposite() {
    for players in 2..=4 {
        let seats = Seat::table(players).unwrap();
        let game = Ludo::new(seats, seats[1]).unwrap();
        assert_eq!(game.seats().collect::<Vec<_>>(), seats);
        assert_eq!((game.first(), game.step()), (seats[1], 0));
        assert_eq!(turn(&game), rolling(seats[1], ATTEMPTS));
        assert_eq!(game.last_change(), Change::Start);
        assert_eq!((game.last_roll(), game.last_move()), (None, None));
        assert!(game.ranking().is_empty() && game.retired().is_empty());
        for seat in Seat::ALL {
            let seated = seats.contains(&seat);
            assert_eq!(game.tokens(seat), seated.then_some([Place::Yard; TOKENS]));
            let state = if seated { SeatState::Playing } else { SeatState::Absent };
            assert_eq!(game.state(seat), state);
        }
    }
    assert!(Ludo::new(&[TWO, FOUR], FOUR).is_some());
    assert!(Ludo::new(&[FOUR, ONE, THREE], ONE).is_some());
    for (seats, first) in [
        (&[][..], ONE),
        (&[ONE], ONE),
        (&[ONE, TWO], ONE),
        (&[ONE, FOUR], ONE),
        (&[ONE, ONE], ONE),
        (&[ONE, THREE, ONE], ONE),
        (&[ONE, TWO, THREE, FOUR, ONE], ONE),
        (&[ONE, THREE], TWO),
    ] {
        assert!(Ludo::new(seats, first).is_none(), "{seats:?}");
    }
    assert!(Seat::table(1).is_none() && Seat::table(5).is_none());
}

#[test]
fn every_seat_starts_ten_fields_on_and_turns_home_before_its_start() {
    for (seat, start, entry) in [(ONE, 0, 39), (TWO, 10, 9), (THREE, 20, 19), (FOUR, 30, 29)] {
        assert_eq!((seat.start_field(), seat.home_entry()), (start, entry));
        assert_eq!(seat.place(YARD), Place::Yard);
        assert_eq!(seat.place(START), Place::Ring(start));
        assert_eq!(seat.place(LAP), Place::Ring(entry));
        assert_eq!(seat.place(LAP + 1), Place::Home(0));
        assert_eq!(seat.place(GOAL), Place::Home(HOME - 1));
        for progress in YARD..=GOAL {
            assert_eq!(seat.progress(seat.place(progress)), progress);
        }
        assert_eq!(Seat::from_index(seat.index()), Some(seat));
    }
    assert_eq!(Seat::from_index(4), None);
    assert_eq!((ONE.opposite(), FOUR.next(), FOUR.opposite()), (THREE, ONE, TWO));
}

#[test]
fn with_all_tokens_in_the_yard_there_are_three_attempts_for_a_six() {
    let mut game = Ludo::new(&[ONE, THREE], ONE).unwrap();
    roll(&mut game, 1);
    assert_eq!(turn(&game), rolling(ONE, 2));
    roll(&mut game, 5);
    assert_eq!(turn(&game), rolling(ONE, 1));
    assert_eq!(game.legal_moves().count(), 0);
    roll(&mut game, 3);
    assert_eq!(turn(&game), rolling(THREE, 3));
    // Der Wurf des Vorgängers bleibt sichtbar.
    assert_eq!(game.last_roll(), Some(Roll { seat: ONE, value: 3 }));
    assert_eq!((game.step(), game.last_change()), (3, Change::Roll));

    roll(&mut game, 2);
    roll(&mut game, 6);
    assert_eq!(turn(&game), (THREE, Expected::Move));
    let moves: Vec<LegalMove> = game.legal_moves().collect();
    assert_eq!(moves.len(), TOKENS);
    for (token, candidate) in (0..).zip(moves) {
        let expected = LegalMove {
            seat: THREE,
            token,
            from: Place::Yard,
            to: Place::Ring(20),
            captured: None,
        };
        assert_eq!(candidate, expected);
        assert!(candidate.leaves_yard() && !candidate.is_capture() && !candidate.enters_home());
        assert_eq!(candidate.path().collect::<Vec<_>>(), [Place::Ring(20)]);
    }
    advance(&mut game, 2);
    assert_eq!(game.token(THREE, 2), Some(Place::Ring(20)));
    assert_eq!(game.occupant(20), Some((THREE, 2)));
    assert_eq!(game.last_move().map(|last| (last.seat, last.token)), Some((THREE, 2)));
    assert_eq!(game.last_change(), Change::Move);
    // Die Sechs gewährt einen weiteren Wurf, aber nur einen: Eine Figur ist draußen.
    assert_eq!(turn(&game), rolling(THREE, 1));
    roll(&mut game, 4);
    advance(&mut game, 2);
    assert_eq!(turn(&game), rolling(ONE, 3));
}

#[test]
fn three_attempts_only_if_nothing_but_a_six_could_move() {
    let attempts = |tokens| match turn(&setup(&[(ONE, tokens), (THREE, YARDED)], ONE)) {
        (ONE, Expected::Roll { attempts }) => attempts,
        other => panic!("{other:?}"),
    };
    assert_eq!(attempts(YARDED), 3);
    // Die Zielreihe ist von hinten gefüllt, dort rückt nichts mehr vor.
    assert_eq!(attempts([0, 0, 43, 44]), 3);
    assert_eq!(attempts([0, 42, 43, 44]), 3);
    assert_eq!(attempts([0, 0, 0, 44]), 3);
    // In der Zielreihe ist noch ein Zug möglich.
    assert_eq!(attempts([0, 0, 41, 44]), 1);
    assert_eq!(attempts([0, 0, 42, 44]), 1);
    assert_eq!(attempts([0, 0, 0, 43]), 1);
    // Eine Figur steht auf dem Rundweg, auch wenn gerade sie nicht ziehen könnte.
    assert_eq!(attempts([0, 0, 5, 44]), 1);
    assert_eq!(attempts([0, 40, 43, 44]), 1);

    // Wer nur einen Wurf hat, setzt nach dem ersten Fehlwurf aus.
    let mut game = setup(&[(ONE, [0, 0, 41, 44]), (THREE, YARDED)], ONE);
    roll(&mut game, 4);
    assert_eq!(turn(&game), rolling(THREE, 3));
    // Mit drei Würfen zählt in der Zielreihe trotzdem keiner als Zug.
    let mut game = setup(&[(ONE, [0, 0, 43, 44]), (THREE, YARDED)], ONE);
    roll(&mut game, 1);
    assert_eq!(turn(&game), rolling(ONE, 2));
}

#[test]
fn a_six_rolls_again_after_every_kind_of_move_and_without_one() {
    // Gewöhnlicher Zug auf dem Rundweg.
    let mut game = setup(&[(ONE, [5, 20, 30, 35]), (THREE, YARDED)], ONE);
    roll(&mut game, 6);
    advance(&mut game, 1);
    assert_eq!(turn(&game), rolling(ONE, 1));
    // Ohne Sechs ist der Nächste dran.
    roll(&mut game, 5);
    advance(&mut game, 0);
    assert_eq!(turn(&game), rolling(THREE, 3));

    // Einzug in die Zielreihe, solange noch nicht alle Figuren dort sind.
    let mut game = setup(&[(ONE, [44, 43, 36, 10]), (THREE, YARDED)], ONE);
    roll(&mut game, 6);
    assert!(game.legal_move(2).unwrap().enters_home());
    advance(&mut game, 2);
    assert_eq!(game.token(ONE, 2), Some(Place::Home(1)));
    assert_eq!(turn(&game), rolling(ONE, 1));

    // Keine Figur kann sechs Felder ziehen: Gewürfelt wird trotzdem noch einmal.
    let mut game = setup(&[(ONE, [39, 40, 43, 44]), (THREE, YARDED)], ONE);
    roll(&mut game, 6);
    assert_eq!(turn(&game), rolling(ONE, 1));
    assert_eq!(game.step(), 1);
}

#[test]
fn a_six_brings_a_token_out_before_anything_else() {
    let game = setup(&[(ONE, [0, 0, 15, 30]), (THREE, YARDED)], ONE);
    assert_eq!(movable(&game, 6), [0, 1]);
    // Ohne Sechs bleibt der Hof zu.
    assert_eq!(movable(&game, 5), [2, 3]);
    // Ist der Hof leer, zieht die Sechs wie jede andere Zahl.
    let game = setup(&[(ONE, [1, 8, 15, 30]), (THREE, YARDED)], ONE);
    assert_eq!(movable(&game, 6), [0, 1, 2, 3]);
}

#[test]
fn an_own_token_on_the_start_field_blocks_the_yard_and_must_move_on() {
    let mut game = setup(&[(ONE, [0, 1, 15, 20]), (THREE, YARDED)], ONE);
    assert_eq!(movable(&game, 6), [1]);
    roll(&mut game, 6);
    refused(&mut game, ONE, Action::Move { token: 0 }, 1, IllegalMove::NotAllowed);
    refused(&mut game, ONE, Action::Move { token: 2 }, 1, IllegalMove::NotAllowed);
    advance(&mut game, 1);
    // Jetzt ist das Startfeld frei, und die Sechs erlaubte einen weiteren Wurf.
    assert_eq!(movable(&game, 6), [0]);

    // Kann die Figur auf dem Startfeld nicht weg, ist jeder andere Zug frei.
    let game = setup(&[(ONE, [0, 1, 7, 20]), (THREE, YARDED)], ONE);
    assert_eq!(movable(&game, 6), [2, 3]);
    // Eine fremde Figur auf dem eigenen Startfeld blockiert nicht.
    let game = setup(&[(ONE, [0, 0, 7, 20]), (THREE, [on(THREE, 0), 0, 0, 0])], ONE);
    assert_eq!(movable(&game, 6), [0, 1]);
}

#[test]
fn the_start_field_must_be_cleared_while_tokens_wait_in_the_yard() {
    let game = setup(&[(ONE, [0, 1, 15, 0]), (THREE, YARDED)], ONE);
    assert_eq!(movable(&game, 3), [1]);
    // Ausnahme: Der Hof ist leer.
    let game = setup(&[(ONE, [1, 15, 20, 30]), (THREE, YARDED)], ONE);
    assert_eq!(movable(&game, 3), [0, 1, 2, 3]);
    // Ausnahme: Das Zielfeld ist von einer eigenen Figur besetzt.
    let game = setup(&[(ONE, [0, 1, 4, 20]), (THREE, YARDED)], ONE);
    assert_eq!(movable(&game, 3), [2, 3]);
    // Das fremde Startfeld verpflichtet zu nichts.
    let game = setup(&[(ONE, [0, 21, 4, 30]), (THREE, YARDED)], ONE);
    assert_eq!(movable(&game, 3), [1, 2, 3]);
}

#[test]
fn tokens_jump_over_others_on_the_ring_but_never_land_on_their_own() {
    let rival = on(THREE, 6);
    let mut game = setup(&[(ONE, [5, 8, 20, 30]), (THREE, [rival, 0, 0, 0])], ONE);
    assert_eq!(movable(&game, 3), [1, 2, 3]);
    assert_eq!(movable(&game, 4), [0, 1, 2, 3]);
    roll(&mut game, 4);
    let jump = game.legal_move(0).unwrap();
    assert_eq!((jump.from, jump.to, jump.captured), (Place::Ring(4), Place::Ring(8), None));
    let path = [Place::Ring(5), Place::Ring(6), Place::Ring(7), Place::Ring(8)];
    assert_eq!(jump.path().collect::<Vec<_>>(), path);
    advance(&mut game, 0);
    // Übersprungene Figuren bleiben stehen.
    assert_eq!(game.token(THREE, 0), Some(Place::Ring(6)));
    assert_eq!(game.token(ONE, 1), Some(Place::Ring(7)));
}

#[test]
fn the_home_column_needs_an_exact_roll() {
    let game = setup(&[(ONE, [40, 10, 11, 20]), (THREE, YARDED)], ONE);
    assert_eq!(movable(&game, 5), [1, 2, 3]);
    assert_eq!(movable(&game, 6), [1, 2, 3]);
    let mut game = game;
    roll(&mut game, 4);
    let entry = game.legal_move(0).unwrap();
    assert_eq!((entry.from, entry.to), (Place::Ring(39), Place::Home(3)));
    assert!(entry.enters_home());
    let path = [Place::Home(0), Place::Home(1), Place::Home(2), Place::Home(3)];
    assert_eq!(entry.path().collect::<Vec<_>>(), path);
    advance(&mut game, 0);
    assert_eq!(game.token(ONE, 0), Some(Place::Home(3)));

    // Der Weg biegt vor dem eigenen Startfeld ab und schlägt dort niemanden.
    let mut game = setup(&[(TWO, [40, 20, 21, 22]), (FOUR, [on(FOUR, 10), 0, 0, 0])], TWO);
    roll(&mut game, 1);
    let entry = game.legal_move(0).unwrap();
    assert_eq!((entry.from, entry.to, entry.captured), (Place::Ring(9), Place::Home(0), None));
    advance(&mut game, 0);
    assert_eq!(game.token(FOUR, 0), Some(Place::Ring(10)));
}

#[test]
fn nobody_jumps_over_own_tokens_inside_the_home_column() {
    let game = setup(&[(ONE, [38, 42, 10, 11]), (THREE, YARDED)], ONE);
    assert_eq!(movable(&game, 3), [0, 2, 3]);
    // Besetzt, übersprungen, übersprungen.
    assert_eq!(movable(&game, 4), [2, 3]);
    assert_eq!(movable(&game, 5), [2, 3]);
    assert_eq!(movable(&game, 6), [2, 3]);
    let mut entering = game;
    roll(&mut entering, 3);
    let path = [Place::Ring(38), Place::Ring(39), Place::Home(0)];
    assert_eq!(entering.legal_move(0).unwrap().path().collect::<Vec<_>>(), path);

    // Auch innerhalb der Zielreihe.
    let game = setup(&[(ONE, [41, 43, 10, 11]), (THREE, YARDED)], ONE);
    assert_eq!(movable(&game, 1), [0, 1, 3]);
    assert_eq!(movable(&game, 2), [2, 3]);
    assert_eq!(movable(&game, 3), [2, 3]);
    let mut inside = game;
    roll(&mut inside, 1);
    let step = inside.legal_move(0).unwrap();
    assert_eq!((step.from, step.to), (Place::Home(0), Place::Home(1)));
    assert!(!step.enters_home());
}

#[test]
fn landing_on_an_opponent_sends_it_back_to_its_yard() {
    let mut game =
        setup(&[(ONE, [5, 20, 30, 35]), (TWO, [on(TWO, 7), 0, 0, 0]), (THREE, YARDED)], ONE);
    roll(&mut game, 3);
    let capture = game.legal_move(0).unwrap();
    assert_eq!(capture.captured, Some((TWO, 0)));
    assert!(capture.is_capture());
    // Kein Schlagzwang: Jede andere Figur darf ebenso ziehen.
    assert_eq!(game.legal_moves().count(), TOKENS);
    assert!(game.legal_moves().skip(1).all(|other| !other.is_capture()));
    advance(&mut game, 0);
    assert_eq!(game.token(TWO, 0), Some(Place::Yard));
    assert_eq!(game.occupant(7), Some((ONE, 0)));
    assert_eq!(game.last_move(), Some(capture));
    assert_eq!(turn(&game), rolling(TWO, 3));

    // Wer nicht schlägt, lässt die Figur stehen.
    let mut game =
        setup(&[(ONE, [5, 20, 30, 35]), (TWO, [on(TWO, 7), 0, 0, 0]), (THREE, YARDED)], ONE);
    roll(&mut game, 3);
    advance(&mut game, 1);
    assert_eq!(game.token(TWO, 0), Some(Place::Ring(7)));
    assert_eq!(game.last_move().unwrap().captured, None);
}

#[test]
fn the_start_field_of_another_seat_is_not_safe() {
    let mut game = setup(&[(ONE, [5, 20, 30, 35]), (TWO, [START, 0, 0, 0]), (THREE, YARDED)], ONE);
    assert_eq!(game.token(TWO, 0), Some(Place::Ring(10)));
    roll(&mut game, 6);
    assert_eq!(game.legal_move(0).unwrap().captured, Some((TWO, 0)));
    advance(&mut game, 0);
    assert_eq!(game.tokens(TWO), Some([Place::Yard; TOKENS]));
    assert_eq!(game.occupant(10), Some((ONE, 0)));
    // Auch nach dem Schlagen gilt die Sechs.
    assert_eq!(turn(&game), rolling(ONE, 1));
}

#[test]
fn leaving_the_yard_captures_an_opponent_on_the_start_field() {
    let mut game = setup(&[(ONE, YARDED), (TWO, [on(TWO, 0), 0, 0, 0]), (THREE, YARDED)], ONE);
    assert_eq!(turn(&game), rolling(ONE, 3));
    roll(&mut game, 6);
    assert_eq!(game.legal_moves().count(), TOKENS);
    assert!(game.legal_moves().all(|candidate| candidate.captured == Some((TWO, 0))));
    advance(&mut game, 1);
    assert_eq!(game.token(ONE, 1), Some(Place::Ring(0)));
    assert_eq!(game.tokens(TWO), Some([Place::Yard; TOKENS]));
    assert_eq!(turn(&game), rolling(ONE, 1));
}

#[test]
fn without_a_legal_move_the_turn_passes_by_itself() {
    let mut game = setup(&[(ONE, [40, 44, 43, 42]), (THREE, YARDED)], ONE);
    assert_eq!(turn(&game), rolling(ONE, 1));
    roll(&mut game, 2);
    assert_eq!(turn(&game), rolling(THREE, 3));
    assert_eq!(game.last_roll(), Some(Roll { seat: ONE, value: 2 }));
    assert_eq!((game.step(), game.legal_moves().count()), (1, 0));
    // Jede Figur stößt auf eine eigene oder käme über das Ziel hinaus.
    let mut game = setup(&[(ONE, [39, 41, 43, 44]), (THREE, YARDED)], ONE);
    roll(&mut game, 2);
    assert_eq!(turn(&game), rolling(THREE, 3));
}

#[test]
fn two_players_end_with_the_first_arrival() {
    let mut game = setup(&[(ONE, [44, 43, 42, 40]), (THREE, YARDED)], ONE);
    roll(&mut game, 1);
    assert_eq!((game.place(ONE), game.place(THREE)), (None, None));
    advance(&mut game, 3);
    assert_eq!(game.standing(), Standing::Over);
    assert!(game.is_over());
    assert_eq!((game.to_move(), game.suggest()), (None, None));
    assert_eq!((game.state(ONE), game.state(THREE)), (SeatState::Finished, SeatState::Playing));
    assert_eq!(game.ranking(), [ONE, THREE]);
    assert_eq!((game.place(ONE), game.place(THREE), game.place(TWO)), (Some(1), Some(2), None));
    assert_eq!(game.tokens(ONE).unwrap().map(|place| matches!(place, Place::Home(_))), [true; 4]);
    for (seat, action) in [(ONE, Action::Roll), (THREE, Action::Move { token: 0 })] {
        refused(&mut game, seat, action, 6, IllegalMove::GameOver);
    }
    refused(&mut game, THREE, Action::Retire, 6, IllegalMove::GameOver);
    assert_eq!(game.retire(ONE), Err(IllegalMove::GameOver));
}

#[test]
fn three_players_play_on_for_second_place() {
    let near = [44, 43, 42, 39];
    let mut game = setup(&[(ONE, [44, 43, 42, 40]), (TWO, near), (THREE, YARDED)], ONE);
    roll(&mut game, 1);
    advance(&mut game, 3);
    assert_eq!(game.state(ONE), SeatState::Finished);
    assert_eq!((game.ranking(), game.place(ONE)), (vec![ONE], Some(1)));
    assert_eq!(turn(&game), rolling(TWO, 1));
    roll(&mut game, 3);
    for _ in 0..3 {
        assert_eq!(game.to_move(), Some(THREE));
        roll(&mut game, 1);
    }
    // Wer im Ziel ist, wird übergangen.
    assert_eq!(turn(&game), rolling(TWO, 1));
    refused(&mut game, ONE, Action::Roll, 1, IllegalMove::NotYourTurn);
    roll(&mut game, 2);
    advance(&mut game, 3);
    assert!(game.is_over());
    assert_eq!(game.ranking(), [ONE, TWO, THREE]);
    assert_eq!(game.place(THREE), Some(3));
}

#[test]
fn four_players_are_ranked_in_order_of_arrival() {
    let near = [44, 43, 42, 40];
    let mut game = setup(&[(ONE, near), (TWO, near), (THREE, YARDED), (FOUR, near)], FOUR);
    for (seat, ranking) in [(FOUR, vec![FOUR]), (ONE, vec![FOUR, ONE])] {
        assert_eq!(game.to_move(), Some(seat));
        roll(&mut game, 1);
        advance(&mut game, 3);
        assert!(!game.is_over());
        assert_eq!(game.ranking(), ranking);
    }
    roll(&mut game, 1);
    advance(&mut game, 3);
    assert!(game.is_over());
    assert_eq!(game.ranking(), [FOUR, ONE, TWO, THREE]);
    assert_eq!(Seat::ALL.map(|seat| game.place(seat)), [Some(2), Some(3), Some(4), Some(1)]);
}

#[test]
fn arriving_with_a_six_does_not_roll_again() {
    let mut game = setup(&[(ONE, [44, 43, 42, 35]), (TWO, YARDED), (THREE, YARDED)], ONE);
    roll(&mut game, 6);
    advance(&mut game, 3);
    assert_eq!(game.state(ONE), SeatState::Finished);
    assert_eq!(turn(&game), rolling(TWO, 3));
}

#[test]
fn retiring_on_the_own_turn_passes_it_on() {
    let mut game = Ludo::new(&[ONE, TWO, THREE], ONE).unwrap();
    game.retire(ONE).unwrap();
    assert_eq!(game.state(ONE), SeatState::Retired);
    assert_eq!((game.tokens(ONE), game.token(ONE, 0)), (None, None));
    assert_eq!(turn(&game), rolling(TWO, 3));
    assert_eq!((game.step(), game.last_change()), (1, Change::Retire));
    assert_eq!(game.retired(), [ONE]);
    // Der letzte Rang steht sofort fest, die anderen noch nicht.
    assert_eq!((game.place(ONE), game.ranking()), (Some(3), vec![ONE]));
    assert_eq!(game.seats().count(), 3);
    refused(&mut game, ONE, Action::Roll, 3, IllegalMove::NotYourTurn);
    assert_eq!(game.retire(ONE), Err(IllegalMove::NotAllowed));

    // Auch nach dem Wurf, wenn schon ein Zug erwartet wird.
    let mut game = setup(&[(ONE, [5, 12, 0, 0]), (TWO, YARDED), (THREE, YARDED)], ONE);
    roll(&mut game, 2);
    assert_eq!(turn(&game), (ONE, Expected::Move));
    game.play(ONE, Action::Retire, 4).unwrap();
    assert_eq!(turn(&game), rolling(TWO, 3));
    assert_eq!(game.legal_moves().count(), 0);
    assert_eq!(game.last_roll(), Some(Roll { seat: ONE, value: 2 }));
    assert_eq!((game.occupant(4), game.occupant(11)), (None, None));
}

#[test]
fn retiring_on_another_turn_leaves_the_turn_alone() {
    let mut game = Ludo::new(&[ONE, TWO, THREE, FOUR], ONE).unwrap();
    roll(&mut game, 2);
    game.play(THREE, Action::Retire, 1).unwrap();
    assert_eq!(turn(&game), rolling(ONE, 2));
    roll(&mut game, 2);
    roll(&mut game, 2);
    assert_eq!(turn(&game), rolling(TWO, 3));
    for die in [1, 2, 3] {
        roll(&mut game, die);
    }
    // Der leere Platz wird übergangen.
    assert_eq!(turn(&game), rolling(FOUR, 3));

    // Mitten im Zug eines anderen: Dessen Züge bleiben, nur die Beute verschwindet.
    let rival = [on(TWO, 6), 0, 0, 0];
    let mut game = setup(&[(ONE, [5, 20, 0, 0]), (TWO, rival), (THREE, YARDED)], ONE);
    roll(&mut game, 2);
    assert_eq!(game.legal_move(0).unwrap().captured, Some((TWO, 0)));
    game.retire(TWO).unwrap();
    assert_eq!(turn(&game), (ONE, Expected::Move));
    assert_eq!(game.legal_moves().map(|candidate| candidate.token).collect::<Vec<_>>(), [0, 1]);
    assert_eq!(game.legal_move(0).unwrap().captured, None);
    assert_eq!(game.occupant(6), None);
    advance(&mut game, 0);
    assert_eq!(game.last_move().unwrap().captured, None);
    assert_eq!(turn(&game), rolling(THREE, 3));
}

#[test]
fn the_last_move_survives_the_retirement_of_those_involved() {
    let rival = [on(TWO, 6), 0, 0, 0];
    let mut game = setup(&[(ONE, [5, 20, 0, 0]), (TWO, rival), (THREE, YARDED)], ONE);
    roll(&mut game, 2);
    advance(&mut game, 0);
    let last = game.last_move().unwrap();
    assert_eq!(last.captured, Some((TWO, 0)));
    game.retire(TWO).unwrap();
    game.retire(ONE).unwrap();
    assert_eq!(game.last_move(), Some(last));
    let bytes = postcard::to_stdvec(&game).unwrap();
    assert_eq!(postcard::from_bytes::<Ludo>(&bytes).unwrap(), game);
}

#[test]
fn a_finished_or_absent_seat_cannot_retire() {
    let home = [44, 43, 42, 41];
    let mut game = setup(&[(ONE, home), (TWO, YARDED), (THREE, YARDED)], TWO);
    assert_eq!(game.ranking(), [ONE]);
    refused(&mut game, ONE, Action::Retire, 1, IllegalMove::NotAllowed);
    refused(&mut game, FOUR, Action::Retire, 1, IllegalMove::NotAllowed);
    let before = game.clone();
    assert_eq!(game.retire(ONE), Err(IllegalMove::NotAllowed));
    assert_eq!(game.retire(FOUR), Err(IllegalMove::NotAllowed));
    assert_eq!(game, before);
    assert_eq!(game.tokens(ONE).unwrap(), [3, 2, 1, 0].map(Place::Home));
}

#[test]
fn the_game_ends_when_retirements_leave_one_seat() {
    let mut game = Ludo::new(&[ONE, THREE], THREE).unwrap();
    game.retire(ONE).unwrap();
    assert!(game.is_over());
    assert_eq!(game.ranking(), [THREE, ONE]);
    assert_eq!(game.retire(THREE), Err(IllegalMove::GameOver));

    // Einer im Ziel, zwei steigen aus: Der Verbliebene wird Zweiter, wer zuerst
    // ging, Letzter.
    let home = [44, 43, 42, 41];
    let mut game = setup(&[(ONE, home), (TWO, YARDED), (THREE, YARDED), (FOUR, YARDED)], THREE);
    game.retire(TWO).unwrap();
    assert!(!game.is_over());
    assert_eq!((game.place(TWO), game.ranking()), (Some(4), vec![ONE, TWO]));
    game.retire(THREE).unwrap();
    assert!(game.is_over());
    assert_eq!(game.ranking(), [ONE, FOUR, THREE, TWO]);
    assert_eq!(game.retired(), [TWO, THREE]);
    assert_eq!(game.state(FOUR), SeatState::Playing);
}

#[test]
fn wrong_seat_wrong_phase_and_wrong_die_change_nothing() {
    let mut game = Ludo::new(&[ONE, THREE], ONE).unwrap();
    refused(&mut game, THREE, Action::Roll, 3, IllegalMove::NotYourTurn);
    refused(&mut game, TWO, Action::Roll, 3, IllegalMove::NotYourTurn);
    refused(&mut game, ONE, Action::Move { token: 0 }, 6, IllegalMove::NotAllowed);
    for die in [0, 7, 8, u8::MAX] {
        for action in [Action::Roll, Action::Move { token: 0 }, Action::Retire] {
            refused(&mut game, ONE, action, die, IllegalMove::NotAllowed);
            refused(&mut game, THREE, action, die, IllegalMove::NotAllowed);
        }
    }

    roll(&mut game, 6);
    refused(&mut game, ONE, Action::Roll, 3, IllegalMove::NotAllowed);
    refused(&mut game, THREE, Action::Move { token: 0 }, 3, IllegalMove::NotYourTurn);
    refused(&mut game, THREE, Action::Roll, 3, IllegalMove::NotYourTurn);
    for token in [4, 5, u8::MAX] {
        refused(&mut game, ONE, Action::Move { token }, 3, IllegalMove::NotAllowed);
    }
    refused(&mut game, ONE, Action::Move { token: 0 }, 0, IllegalMove::NotAllowed);
    assert_eq!(game.legal_move(4), None);

    // Figuren, die mit diesem Wurf nicht ziehen können.
    let mut game = setup(&[(ONE, [5, 8, 42, 0]), (THREE, YARDED)], ONE);
    roll(&mut game, 3);
    for token in [0, 2, 3] {
        refused(&mut game, ONE, Action::Move { token }, 3, IllegalMove::NotAllowed);
    }
    advance(&mut game, 1);
}

#[test]
fn every_change_advances_the_counter_by_one() {
    let mut game = Ludo::new(&[ONE, TWO, THREE], ONE).unwrap();
    roll(&mut game, 6);
    assert_eq!((game.step(), game.last_change()), (1, Change::Roll));
    advance(&mut game, 0);
    assert_eq!((game.step(), game.last_change()), (2, Change::Move));
    game.retire(THREE).unwrap();
    assert_eq!((game.step(), game.last_change()), (3, Change::Retire));
    refused(&mut game, TWO, Action::Roll, 1, IllegalMove::NotYourTurn);
    assert_eq!(game.step(), 3);

    game.record.steps = u16::MAX;
    roll(&mut game, 1);
    assert_eq!(game.step(), 0);
}

#[test]
fn paths_follow_the_ring_across_its_seam() {
    let mut game = setup(&[(TWO, [on(TWO, 38), 0, 0, 0]), (FOUR, YARDED)], TWO);
    roll(&mut game, 3);
    let wrap = game.legal_move(0).unwrap();
    let path = [Place::Ring(39), Place::Ring(0), Place::Ring(1)];
    assert_eq!(wrap.path().collect::<Vec<_>>(), path);
    assert_eq!(wrap.to, Place::Ring(1));
}

#[test]
fn the_suggestion_prefers_captures_then_the_home_column() {
    let rival = [on(THREE, 6), 0, 0, 0];
    let game = setup(&[(ONE, [5, 20, 30, 38]), (THREE, rival)], ONE);
    assert_eq!(game.suggest(), Some(Action::Roll));
    let suggested = |game: &Ludo, die| {
        let mut game = game.clone();
        roll(&mut game, die);
        game.suggest()
    };
    // Schlagen, obwohl eine andere Figur in die Zielreihe käme oder weiter vorn ist.
    assert_eq!(suggested(&game, 2), Some(Action::Move { token: 0 }));
    assert_eq!(suggested(&game, 3), Some(Action::Move { token: 3 }));
    // Aus dem Hof heraus: bei Gleichstand die Figur mit der kleinsten Nummer.
    let fresh = Ludo::new(&[ONE, THREE], ONE).unwrap();
    assert_eq!(suggested(&fresh, 6), Some(Action::Move { token: 0 }));
}

#[test]
fn the_suggestion_saves_a_threatened_token_and_otherwise_runs_ahead() {
    // Der Verfolger steht zwei Felder hinter der zweiten Figur.
    let chaser = [on(THREE, 17), 0, 0, 0];
    let game = setup(&[(ONE, [5, 20, 28, 33]), (THREE, chaser)], ONE);
    let suggested = |game: &Ludo, die| {
        let mut game = game.clone();
        roll(&mut game, die);
        game.suggest()
    };
    assert_eq!(suggested(&game, 5), Some(Action::Move { token: 1 }));
    // Ohne Bedrohung zieht die vorderste Figur.
    let calm = setup(&[(ONE, [5, 20, 28, 33]), (THREE, YARDED)], ONE);
    assert_eq!(suggested(&calm, 2), Some(Action::Move { token: 3 }));
    // Die vorderste Figur liefe dem Verfolger vor die Füße, also die nächste.
    let lurking = [on(THREE, 35), 0, 0, 0];
    let game = setup(&[(ONE, [5, 20, 28, 33]), (THREE, lurking)], ONE);
    assert_eq!(suggested(&game, 5), Some(Action::Move { token: 1 }));
    // Vor einem fremden Hof voller Figuren ist das Startfeld gefährlich.
    assert_eq!(calm.record.table.danger(ONE, on(ONE, 20)), 1);
    assert_eq!(calm.record.table.danger(ONE, on(ONE, 21)), 0);
}

/// Kleiner Zufallsgenerator nur für die Tests (`SplitMix64`).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }

    fn die(&mut self) -> u8 {
        self.below(6) as u8 + 1
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())]
    }
}

/// Prüft alles, was in jedem Stand gelten muss, und dass er die Übertragung übersteht.
/// Liefert ihn in übertragener Form.
fn check(game: &Ludo) -> Vec<u8> {
    let seats: Vec<Seat> = game.seats().collect();
    assert!((2..=4).contains(&seats.len()));
    let mut ring = Vec::new();
    for seat in Seat::ALL {
        let Some(tokens) = game.tokens(seat) else {
            assert!(matches!(game.state(seat), SeatState::Absent | SeatState::Retired));
            continue;
        };
        for (token, place) in (0..).zip(tokens) {
            let same = tokens.iter().filter(|&&other| other == place).count();
            assert!(place == Place::Yard || same == 1, "{seat:?}: zwei Figuren auf {place:?}");
            match place {
                Place::Yard => {}
                Place::Ring(field) => {
                    assert!(field < RING);
                    assert_eq!(game.occupant(field), Some((seat, token)));
                    ring.push(field);
                }
                Place::Home(index) => assert!(index < HOME),
            }
        }
        let home = tokens.iter().all(|place| matches!(place, Place::Home(_)));
        assert_eq!(game.state(seat) == SeatState::Finished, home);
    }
    ring.sort_unstable();
    assert!(ring.is_sorted_by(|one, other| one < other), "zwei Figuren auf einem Feld: {ring:?}");

    let count = |state| seats.iter().filter(|&&seat| game.state(seat) == state).count();
    let (playing, finished) = (count(SeatState::Playing), count(SeatState::Finished));
    let retired = count(SeatState::Retired);
    assert_eq!(playing + finished + retired, seats.len());
    assert_eq!(game.retired().len(), retired);
    let ranking = game.ranking();
    let places: Vec<u8> = ranking.iter().map(|&seat| game.place(seat).unwrap()).collect();
    assert!(places.is_sorted_by(|earlier, later| earlier < later), "{ranking:?}: {places:?}");
    assert!(places.iter().all(|&place| (1..=seats.len()).contains(&usize::from(place))));
    assert!(Seat::ALL.iter().all(|seat| ranking.contains(seat) == game.place(*seat).is_some()));

    match game.standing() {
        Standing::Over => {
            assert_eq!(playing, 1);
            assert_eq!(places, (1..).take(seats.len()).collect::<Vec<u8>>());
            assert_eq!(game.legal_moves().count(), 0);
            assert_eq!((game.suggest(), game.to_move()), (None, None));
        }
        Standing::Turn { seat, expected } => {
            assert!(playing >= 2);
            assert_eq!(ranking.len(), finished + retired);
            assert_eq!((game.state(seat), game.to_move()), (SeatState::Playing, Some(seat)));
            let action = game.suggest().unwrap();
            match expected {
                Expected::Roll { attempts } => {
                    // Drei Würfe genau dann, wenn auch eine Fünf nichts bewegen könnte.
                    let table = &game.record.table;
                    let ring =
                        game.tokens(seat).unwrap().iter().any(|p| matches!(p, Place::Ring(_)));
                    let stuck = (1..SIX).all(|die| table.legal(seat, die).is_empty());
                    let allowed = if stuck && !ring { ATTEMPTS } else { 1 };
                    assert_eq!(table.attempts(seat), allowed);
                    assert!((1..=allowed).contains(&attempts));
                    assert_eq!((action, game.legal_moves().count()), (Action::Roll, 0));
                }
                Expected::Move => check_moves(game, seat, action),
            }
        }
    }

    let bytes = postcard::to_stdvec(game).unwrap();
    assert!(bytes.len() <= SIZE_BOUND, "{} Byte", bytes.len());
    assert_eq!(&postcard::from_bytes::<Ludo>(&bytes).unwrap(), game);
    bytes
}

fn check_moves(game: &Ludo, seat: Seat, suggested: Action) {
    let roll = game.last_roll().unwrap();
    assert_eq!(roll.seat, seat);
    let moves: Vec<LegalMove> = game.legal_moves().collect();
    assert_ne!(moves.len(), 0);
    assert!(moves.iter().any(|candidate| suggested == Action::Move { token: candidate.token }));
    for candidate in moves {
        assert_eq!(candidate.seat, seat);
        assert_eq!(game.token(seat, candidate.token), Some(candidate.from));
        assert_eq!(game.legal_move(candidate.token), Some(candidate));
        assert!(game.tokens(seat).unwrap().iter().all(|&own| own != candidate.to));
        let path: Vec<Place> = candidate.path().collect();
        assert_eq!(path.last(), Some(&candidate.to));
        let length = if candidate.leaves_yard() { 1 } else { usize::from(roll.value) };
        assert_eq!(path.len(), length);
        let target = match candidate.to {
            Place::Ring(field) => game.occupant(field),
            Place::Yard | Place::Home(_) => None,
        };
        assert_eq!(candidate.captured, target);
    }
}

/// Würfelt für den Platz am Zug und zieht den Vorschlag oder irgendeinen erlaubten Zug.
fn fair_action(game: &Ludo, rng: &mut Rng) -> Action {
    let moves: Vec<LegalMove> = game.legal_moves().collect();
    if moves.is_empty() || rng.below(2) == 0 {
        game.suggest().unwrap()
    } else {
        Action::Move { token: rng.pick(&moves).token }
    }
}

/// Führt einen beliebigen Auftrag aus und prüft die Folgen. Liefert den neuen Stand
/// in übertragener Form, wenn der Auftrag galt.
fn attempt(game: &mut Ludo, seat: Seat, action: Action, die: u8) -> Option<Vec<u8>> {
    let before = game.clone();
    if game.play(seat, action, die).is_ok() {
        assert_eq!(game.step(), before.step() + 1);
        Some(check(game))
    } else {
        assert_eq!(*game, before);
        None
    }
}

/// Spielt eine Partie zu Ende, gestört von unsinnigen Aufträgen und auf Wunsch von
/// Ausstiegen. Jeder Stand geht in übertragener Form an `visit`.
fn playout(seed: u64, players: usize, retirements: bool, mut visit: impl FnMut(Vec<u8>)) -> Ludo {
    let mut rng = Rng(seed);
    let seats: Vec<Seat> = match players {
        2 => rng.pick(&[[ONE, THREE], [TWO, FOUR]]).to_vec(),
        3 => {
            let empty = rng.pick(&Seat::ALL);
            Seat::ALL.into_iter().filter(|&seat| seat != empty).collect()
        }
        _ => Seat::ALL.to_vec(),
    };
    let mut game = Ludo::new(&seats, rng.pick(&seats)).unwrap();
    visit(check(&game));
    for _ in 0..STEP_LIMIT {
        let Some(seat) = game.to_move() else {
            assert_eq!(game.ranking().len(), players);
            return game;
        };
        let state = match rng.below(400) {
            0 if retirements => attempt(&mut game, rng.pick(&Seat::ALL), Action::Retire, rng.die()),
            0..20 => {
                let token = rng.below(6) as u8;
                let action = rng.pick(&[Action::Roll, Action::Move { token }]);
                attempt(&mut game, rng.pick(&Seat::ALL), action, rng.below(9) as u8)
            }
            _ => {
                let action = fair_action(&game, &mut rng);
                let state = attempt(&mut game, seat, action, rng.die());
                assert!(state.is_some(), "{action:?} abgelehnt");
                state
            }
        };
        state.into_iter().for_each(&mut visit);
    }
    panic!("Partie {seed} mit {players} Spielern endet nicht");
}

/// Viele Partien mit festen Zufallsfolgen, jede zweite mit Ausstiegen. Verteilt auf
/// mehrere Threads, weil jeder Stand geprüft und übertragen wird und das dauert.
fn playouts(players: usize, games: u64) {
    const SHARDS: u64 = 8;
    let shard = |shard: u64| {
        let (mut largest, mut with_retirement) = (0, 0);
        for seed in (shard..games).step_by(SHARDS as usize) {
            let visit = |state: Vec<u8>| largest = largest.max(state.len());
            let last = playout(seed * 8 + players as u64, players, seed % 2 == 0, visit);
            with_retirement += u64::from(!last.retired().is_empty());
        }
        (largest, with_retirement)
    };
    let results: Vec<(usize, u64)> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..SHARDS).map(|index| scope.spawn(move || shard(index))).collect();
        threads.into_iter().map(|thread| thread.join().unwrap()).collect()
    });
    let largest = results.iter().map(|&(largest, _)| largest).max().unwrap();
    let with_retirement: u64 = results.iter().map(|&(_, count)| count).sum();
    assert!(largest <= SIZE_BOUND);
    // Sonst prüfte der Test die Ausstiege gar nicht.
    assert!(with_retirement > games / 8, "{with_retirement}");
}

#[test]
fn random_games_of_two_always_end_and_keep_every_invariant() {
    playouts(2, 1000);
}

#[test]
fn random_games_of_three_always_end_and_keep_every_invariant() {
    playouts(3, 600);
}

#[test]
fn random_games_of_four_always_end_and_keep_every_invariant() {
    playouts(4, 400);
}

#[test]
fn the_largest_possible_state_stays_small() {
    // Alles belegt, was Platz kostet: vier Plätze, ein Zug mit Beute, hoher Zähler.
    // In den Zufallspartien sind es höchstens 42 Byte.
    let mut game = setup(
        &[(ONE, [5, 20, 30, 35]), (TWO, [on(TWO, 7), 30, 31, 32]), (THREE, YARDED), (FOUR, YARDED)],
        ONE,
    );
    roll(&mut game, 3);
    advance(&mut game, 0);
    game.record.steps = u16::MAX;
    let bytes = postcard::to_stdvec(&game).unwrap();
    assert_eq!(postcard::from_bytes::<Ludo>(&bytes).unwrap(), game);
    assert!(bytes.len() <= SIZE_BOUND, "{} Byte", bytes.len());
    assert!(bytes.len() > SIZE_BOUND - 8, "{} Byte: Die Grenze ist zu großzügig", bytes.len());
}

/// Spielt einen Stand aus dem Netz ein Stück weiter; nichts davon darf abstürzen.
fn exercise(mut game: Ludo, rng: &mut Rng, steps: usize) {
    check(&game);
    for _ in 0..steps {
        let Some(seat) = game.to_move() else { return };
        let action = fair_action(&game, rng);
        assert!(attempt(&mut game, seat, action, rng.die()).is_some());
    }
}

#[test]
fn corrupted_states_are_refused_or_playable() {
    let mut rng = Rng(7);
    let (mut accepted, mut refused) = (0, 0);
    for (seed, players) in [(1, 2), (2, 3), (3, 4), (4, 4)] {
        let mut states = Vec::new();
        playout(seed, players, true, |state| states.push(state));
        for bytes in states.iter().step_by(states.len() / 3 + 1) {
            for index in 0..bytes.len() {
                for value in 0..=u8::MAX {
                    let mut broken = bytes.clone();
                    broken[index] = value;
                    match postcard::from_bytes::<Ludo>(&broken) {
                        Ok(game) => {
                            accepted += 1;
                            exercise(game, &mut rng, 8);
                        }
                        Err(_) => refused += 1,
                    }
                }
            }
            // Abgeschnittene und verlängerte Stände.
            for length in 0..bytes.len() {
                assert!(postcard::from_bytes::<Ludo>(&bytes[..length]).is_err());
            }
        }
    }
    assert!(accepted > 1000 && refused > 50_000, "{accepted} angenommen, {refused} abgelehnt");
}

#[test]
fn garbage_never_panics() {
    let mut rng = Rng(11);
    let mut accepted = 0;
    for round in 0..60_000 {
        let length = rng.below(SIZE_BOUND + 8);
        // Kleine Werte kommen an den Prüfungen der Aufzählungen vorbei und damit tiefer.
        let bytes: Vec<u8> = (0..length)
            .map(|_| if round % 4 == 0 { rng.next() as u8 } else { rng.below(8) as u8 })
            .collect();
        if let Ok(game) = postcard::from_bytes::<Ludo>(&bytes) {
            accepted += 1;
            exercise(game, &mut rng, 8);
        }
    }
    // Zufall trifft fast nie einen stimmigen Stand; gezielt verdorbene prüft der
    // Test davor.
    assert!(accepted < 60_000);
}

#[test]
fn impossible_states_are_refused() {
    let valid = setup(&[(ONE, [5, 20, 0, 44]), (TWO, [3, 0, 0, 0]), (THREE, YARDED)], ONE);
    let spoiled = |spoil: &dyn Fn(&mut Record)| {
        let mut record = valid.record.clone();
        spoil(&mut record);
        Ludo::try_from(record).is_err()
    };
    assert!(!spoiled(&|_| ()));
    let tokens =
        |seat, tokens| move |record: &mut Record| record.table.set(seat, Player::Active(tokens));

    // Figuren.
    assert!(spoiled(&tokens(ONE, [5, 5, 0, 44])), "zwei eigene Figuren auf einem Feld");
    assert!(spoiled(&tokens(ONE, [5, 20, 44, 44])), "zwei eigene Figuren auf einem Zielfeld");
    assert!(spoiled(&tokens(ONE, [on(ONE, 12), 20, 0, 44])), "zwei fremde Figuren auf einem Feld");
    assert!(spoiled(&tokens(ONE, [5, 20, 0, 45])), "hinter der Zielreihe");
    assert!(spoiled(&tokens(ONE, [5, 20, 0, u8::MAX])), "weit hinter der Zielreihe");
    // Plätze.
    assert!(spoiled(&|record| record.table.set(THREE, Player::Absent)), "zu zweit nebeneinander");
    assert!(spoiled(&|record| {
        record.table.set(TWO, Player::Absent);
        record.table.set(THREE, Player::Absent);
    }));
    assert!(spoiled(&|record| record.first = FOUR), "Beginn durch einen leeren Platz");
    // Listen.
    assert!(spoiled(&|record| record.finished.push(ONE)), "im Ziel, aber noch unterwegs");
    assert!(spoiled(&tokens(THREE, [41, 42, 43, 44])), "alle im Ziel, aber nicht gelistet");
    assert!(spoiled(&|record| record.retired.push(TWO)), "ausgestiegen, aber noch am Brett");
    assert!(spoiled(&|record| record.table.set(THREE, Player::Retired)), "ungelisteter Ausstieg");
    assert!(spoiled(&|record| {
        record.table.set(THREE, Player::Retired);
        record.retired = vec![THREE, THREE];
    }));
    assert!(spoiled(&|record| record.retired = vec![FOUR; 300]));
    // Wer dran ist.
    assert!(spoiled(&|record| record.phase = Phase::Over), "Ende mit drei Plätzen im Rennen");
    assert!(spoiled(&|record| record.phase = Phase::Roll { seat: FOUR, attempts: 1 }));
    assert!(spoiled(&|record| record.phase = Phase::Roll { seat: ONE, attempts: 0 }));
    assert!(spoiled(&|record| record.phase = Phase::Roll { seat: ONE, attempts: 2 }));
    assert!(spoiled(&|record| record.phase = Phase::Roll { seat: THREE, attempts: 4 }));
    assert!(spoiled(&|record| record.phase = Phase::Move { seat: ONE }), "Zug ohne Wurf");
    assert!(spoiled(&|record| {
        record.phase = Phase::Move { seat: ONE };
        record.roll = Some(Roll { seat: TWO, value: 2 });
        record.change = Change::Roll;
    }));
    assert!(spoiled(&|record| {
        record.phase = Phase::Move { seat: THREE };
        record.roll = Some(Roll { seat: THREE, value: 2 });
        record.change = Change::Roll;
    }));
    // Wurf und letzter Zug.
    for value in [0, 7, u8::MAX] {
        assert!(spoiled(&|record| record.roll = Some(Roll { seat: ONE, value })));
    }
    assert!(spoiled(&|record| record.roll = Some(Roll { seat: FOUR, value: 3 })));
    let hop = Hop { seat: ONE, token: 0, from: 2, to: 5, captured: None };
    let moved = |hop| {
        move |record: &mut Record| {
            record.moved = Some(hop);
            record.change = Change::Move;
        }
    };
    assert!(!spoiled(&moved(hop)));
    assert!(!spoiled(&moved(Hop { captured: Some((TWO, 1)), ..hop })));
    for broken in [
        Hop { token: 1, ..hop },
        Hop { token: 4, ..hop },
        Hop { from: 5, ..hop },
        Hop { from: 6, ..hop },
        Hop { from: YARD, ..hop },
        Hop { seat: FOUR, ..hop },
        Hop { captured: Some((TWO, 0)), ..hop },
        Hop { captured: Some((ONE, 2)), ..hop },
        Hop { captured: Some((FOUR, 0)), ..hop },
        Hop { captured: Some((TWO, 4)), ..hop },
        Hop { seat: ONE, token: 3, from: 40, to: 44, captured: Some((TWO, 1)) },
        Hop { seat: TWO, token: 0, from: YARD, to: 3, captured: None },
    ] {
        assert!(spoiled(&moved(broken)), "{broken:?}");
    }
    // Was zuletzt geschah.
    for change in [Change::Roll, Change::Move, Change::Retire] {
        assert!(spoiled(&|record| record.change = change), "{change:?} ohne Spur");
    }
    assert!(spoiled(&|record| record.roll = Some(Roll { seat: ONE, value: 3 })), "Wurf am Beginn");
}
