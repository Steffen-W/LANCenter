use super::{
    position::{Castling, Setup, Wing},
    *,
};

/// Größe, die der übertragene Stand nie überschreitet; ein Rahmen fasst 32 KiB.
const SIZE_BOUND: usize = 512;

const ONE: Side = Side::One;
const TWO: Side = Side::Two;

fn sq(name: &str) -> Square {
    let name = name.as_bytes();
    Square::new(name[0] - b'a', name[1] - b'1').unwrap()
}

/// Zug in der Schreibweise „e2e4“ oder mit Umwandlung „e7e8q“.
fn request(text: &str) -> Move {
    let promotion = text.chars().nth(4).map(|letter| match letter {
        'q' => Promotion::Queen,
        'r' => Promotion::Rook,
        'b' => Promotion::Bishop,
        'n' => Promotion::Knight,
        _ => panic!("unbekannte Umwandlung in {text}"),
    });
    Move { from: sq(&text[..2]), to: sq(&text[2..4]), promotion }
}

fn step(text: &str) -> Action {
    Action::Move(request(text))
}

/// Spielt Züge abwechselnd für die Partei, die gerade am Zug ist.
fn play(game: &mut Chess, moves: &str) {
    for text in moves.split_whitespace() {
        let side = game.side(game.to_move());
        game.play(side, step(text)).unwrap_or_else(|error| panic!("{text}: {error}"));
    }
}

fn played(moves: &str) -> Chess {
    let mut game = Chess::new(ONE);
    play(&mut game, moves);
    game
}

/// Liest die ersten vier Felder einer FEN; die Zähler dahinter braucht kein Test.
fn fen(text: &str) -> Position {
    let mut fields = text.split_whitespace();
    let mut squares = [None; 64];
    for (row, line) in fields.next().unwrap().split('/').enumerate() {
        let mut file = 0;
        for letter in line.chars() {
            if let Some(gap) = letter.to_digit(10) {
                file += gap as usize;
                continue;
            }
            let kind = match letter.to_ascii_lowercase() {
                'p' => PieceKind::Pawn,
                'n' => PieceKind::Knight,
                'b' => PieceKind::Bishop,
                'r' => PieceKind::Rook,
                'q' => PieceKind::Queen,
                'k' => PieceKind::King,
                _ => panic!("unbekannter Stein in {text}"),
            };
            let color = if letter.is_ascii_uppercase() { Color::White } else { Color::Black };
            squares[(7 - row) * 8 + file] = Some(Piece { color, kind });
            file += 1;
        }
        assert_eq!(file, 8, "{text}");
    }
    let turn = match fields.next().unwrap() {
        "w" => Color::White,
        "b" => Color::Black,
        other => panic!("unbekannte Farbe {other}"),
    };
    let mut castling = Castling::default();
    for letter in fields.next().unwrap().chars() {
        match letter {
            'K' => castling.grant(Color::White, Wing::King),
            'Q' => castling.grant(Color::White, Wing::Queen),
            'k' => castling.grant(Color::Black, Wing::King),
            'q' => castling.grant(Color::Black, Wing::Queen),
            _ => {}
        }
    }
    let en_passant = Some(fields.next().unwrap()).filter(|&field| field != "-").map(sq);
    let position = Position { squares, turn, castling, en_passant };
    assert!(position.is_sound(), "{text}");
    position
}

/// Partie ab einer FEN. Was zur Grundstellung fehlt, gilt als geschlagen.
fn from_fen(text: &str) -> Chess {
    let position = fen(text);
    let mut captured = Captured::default();
    for color in [Color::White, Color::Black] {
        for (kind, initial) in [
            (PieceKind::Knight, 2),
            (PieceKind::Bishop, 2),
            (PieceKind::Rook, 2),
            (PieceKind::Queen, 1),
        ] {
            for _ in position.count(color, Some(kind))..initial {
                captured.add(color, kind);
            }
        }
        for _ in position.count(color, None) + captured.total(color)..ARMY {
            captured.add(color, PieceKind::Pawn);
        }
    }
    Chess::resume(ONE, position, 0, captured)
}

fn perft(position: &Position, depth: u32) -> u64 {
    let moves = position.legal_moves();
    if depth <= 1 {
        return moves.len() as u64;
    }
    moves
        .into_iter()
        .map(|candidate| {
            let mut next = position.clone();
            next.apply(candidate);
            perft(&next, depth - 1)
        })
        .sum()
}

fn assert_perft(text: &str, counts: &[u64]) {
    let position = fen(text);
    for (depth, &count) in (1..).zip(counts) {
        assert_eq!(perft(&position, depth), count, "{text}, Tiefe {depth}");
    }
}

fn round_trip(game: &Chess) -> Vec<u8> {
    let bytes = postcard::to_stdvec(game).unwrap();
    assert_eq!(&postcard::from_bytes::<Chess>(&bytes).unwrap(), game);
    bytes
}

fn targets(game: &Chess, from: &str) -> Vec<String> {
    let mut targets: Vec<_> =
        game.legal_moves_from(sq(from)).map(|candidate| candidate.to.to_string()).collect();
    targets.sort();
    targets.dedup();
    targets
}

fn can(game: &Chess, text: &str) -> bool {
    game.legal_moves().iter().any(|candidate| candidate.action() == step(text))
}

/// Einfacher Zufall mit festem Anfang, damit die Tests immer dasselbe prüfen.
fn random(state: &mut u64) -> usize {
    *state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    (*state >> 33) as usize
}

fn random_game(seed: u64, plies: usize) -> Chess {
    let mut state = seed;
    let mut game = Chess::new(ONE);
    for _ in 0..plies {
        let legal = game.legal_moves();
        if legal.is_empty() {
            break;
        }
        let action = legal[random(&mut state) % legal.len()].action();
        game.play(game.side(game.to_move()), action).unwrap();
    }
    game
}

#[test]
fn perft_of_the_initial_position() {
    assert_eq!(perft(&Position::initial(), 1), 20);
    let start = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq -";
    assert_eq!(fen(start), Position::initial());
    assert_perft(start, &[20, 400, 8902, 197_281]);
}

#[test]
fn perft_of_kiwipete() {
    let kiwipete = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq -";
    assert_perft(kiwipete, &[48, 2039, 97_862]);
}

#[test]
fn perft_of_an_endgame_with_pins_and_en_passant() {
    assert_perft("8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - -", &[14, 191, 2812, 43_238]);
}

#[test]
fn perft_with_promotions_and_checks() {
    let position = "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1";
    assert_perft(position, &[6, 264, 9467]);
}

#[test]
fn perft_with_a_promotion_next_to_castling() {
    let position = "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8";
    assert_perft(position, &[44, 1486, 62_379]);
}

#[test]
fn squares_know_their_file_and_rank() {
    assert_eq!(Square::all().count(), 64);
    for (index, square) in (0..).zip(Square::all()) {
        assert_eq!(Square::new(square.file(), square.rank()), Some(square));
        assert_eq!(u8::from(square), index);
        assert_eq!(Square::try_from(index), Ok(square));
    }
    assert_eq!((sq("e4").file(), sq("e4").rank()), (4, 3));
    assert_eq!(sq("h8").to_string(), "h8");
    assert!(sq("a1").is_dark() && !sq("h1").is_dark());
    assert_eq!(Square::new(8, 0), None);
    assert_eq!(Square::new(0, 8), None);
    assert_eq!(Square::try_from(64), Err(OffBoard));
    assert!(postcard::from_bytes::<Square>(&[63]).is_ok());
    assert!(postcard::from_bytes::<Square>(&[64]).is_err());
}

#[test]
fn a_new_game_shows_the_initial_position() {
    let game = Chess::new(TWO);
    assert_eq!((game.first(), game.side(Color::White), game.color(ONE)), (TWO, TWO, Color::Black));
    assert_eq!(game.status(), Status::Turn(TWO));
    assert_eq!(game.standing(), Standing::Turn(Color::White));
    assert_eq!((game.turn(), game.last_move(), game.check()), (0, None, None));
    assert_eq!(game.pieces().count(), 32);
    assert_eq!(game.piece(sq("d1")), Some(Piece { color: Color::White, kind: PieceKind::Queen }));
    assert_eq!(game.piece(sq("e8")), Some(Piece { color: Color::Black, kind: PieceKind::King }));
    assert_eq!(game.piece(sq("e4")), None);
    assert_eq!(
        (game.king(Color::White), game.king(Color::Black)),
        (Some(sq("e1")), Some(sq("e8")))
    );
    assert_eq!(game.legal_moves().len(), 20);
    assert_eq!(targets(&game, "g1"), ["f3", "h3"]);
    assert_eq!(targets(&game, "e2"), ["e3", "e4"]);
    assert!(targets(&game, "e1").is_empty() && targets(&game, "e7").is_empty());
    assert_eq!(game.captured(Color::White).count() + game.captured(Color::Black).count(), 0);
}

#[test]
fn fools_mate_and_scholars_mate() {
    let game = played("f2f3 e7e5 g2g4 d8h4");
    let mated = Standing::Won { winner: Color::Black, reason: WinReason::Checkmate };
    assert_eq!((game.standing(), game.status()), (mated, Status::Won(TWO)));
    assert_eq!(game.check(), Some(sq("e1")));
    assert_eq!(game.legal_moves(), []);
    assert_eq!(game.turn(), 4);

    let before = played("e2e4 e7e5 f1c4 b8c6 d1h5 g8f6");
    assert_eq!(before.status(), Status::Turn(ONE));
    let game = played("e2e4 e7e5 f1c4 b8c6 d1h5 g8f6 h5f7");
    let won = Standing::Won { winner: Color::White, reason: WinReason::Checkmate };
    assert_eq!((game.standing(), game.status()), (won, Status::Won(ONE)));
    assert_eq!(game.captured(Color::Black).collect::<Vec<_>>(), [PieceKind::Pawn]);
    let last = game.last_move().unwrap();
    assert_eq!((last.from, last.to, last.piece), (sq("h5"), sq("f7"), PieceKind::Queen));
    assert_eq!(last.captured, Some((sq("f7"), PieceKind::Pawn)));
    assert!(last.is_capture() && !last.is_en_passant() && !last.is_castling());
}

#[test]
fn check_restricts_the_legal_moves() {
    let game = played("e2e4 f7f5 d1h5");
    assert_eq!(game.status(), Status::Turn(TWO));
    assert_eq!(game.check(), Some(sq("e8")));
    let replies: Vec<_> = game.legal_moves().iter().map(|reply| (reply.from, reply.to)).collect();
    assert_eq!(replies, [(sq("g7"), sq("g6"))]);
    // Ein gefesselter Stein darf die Linie zum König nicht verlassen.
    let pinned = from_fen("4r2k/8/8/8/8/8/4R3/4K3 w - -");
    assert_eq!(targets(&pinned, "e2"), ["e3", "e4", "e5", "e6", "e7", "e8"]);
}

#[test]
fn stalemate_is_a_draw() {
    let mut game = from_fen("7k/8/6K1/8/8/5Q2/8/8 w - -");
    play(&mut game, "f3f7");
    assert_eq!(game.standing(), Standing::Draw(DrawReason::Stalemate));
    assert_eq!((game.status(), game.check()), (Status::Draw, None));
    assert_eq!(game.legal_moves(), []);
    assert_eq!(game.play(TWO, step("h8g8")), Err(IllegalMove::GameOver));
}

#[test]
fn castling_moves_king_and_rook() {
    let mut game = from_fen("r3k2r/8/8/8/8/8/8/R3K2R w KQkq -");
    assert_eq!(targets(&game, "e1"), ["c1", "d1", "d2", "e2", "f1", "f2", "g1"]);
    play(&mut game, "e1g1");
    let last = game.last_move().unwrap();
    assert!(last.is_castling() && !last.is_capture());
    assert_eq!(last.rook, Some((sq("h1"), sq("f1"))));
    let white = |kind| Some(Piece { color: Color::White, kind });
    assert_eq!(game.piece(sq("g1")), white(PieceKind::King));
    assert_eq!(game.piece(sq("f1")), white(PieceKind::Rook));
    assert_eq!((game.piece(sq("e1")), game.piece(sq("h1"))), (None, None));

    play(&mut game, "e8c8");
    assert_eq!(game.last_move().unwrap().rook, Some((sq("a8"), sq("d8"))));
    let black = |kind| Some(Piece { color: Color::Black, kind });
    assert_eq!(game.piece(sq("c8")), black(PieceKind::King));
    assert_eq!(game.piece(sq("d8")), black(PieceKind::Rook));
    assert_eq!((game.piece(sq("e8")), game.piece(sq("a8"))), (None, None));
    round_trip(&game);
}

#[test]
fn castling_needs_every_condition() {
    for (name, position, moves, short, long) in [
        ("alles erfüllt", "r3k2r/8/8/8/8/8/8/R3K2R w KQkq -", "", true, true),
        ("ohne Recht", "r3k2r/8/8/8/8/8/8/R3K2R w kq -", "", false, false),
        ("nur ein Recht", "r3k2r/8/8/8/8/8/8/R3K2R w Qkq -", "", false, true),
        (
            "König hat gezogen",
            "r3k2r/8/8/8/8/8/8/R3K2R w KQkq -",
            "e1e2 a8b8 e2e1 b8a8",
            false,
            false,
        ),
        (
            "Turm h hat gezogen",
            "r3k2r/8/8/8/8/8/8/R3K2R w KQkq -",
            "h1h2 a8b8 h2h1 b8a8",
            false,
            true,
        ),
        (
            "Turm a hat gezogen",
            "r3k2r/8/8/8/8/8/8/R3K2R w KQkq -",
            "a1a2 h8g8 a2a1 g8h8",
            true,
            false,
        ),
        ("Turm h geschlagen", "r3k2r/8/8/8/8/8/6b1/R3K2R b KQkq -", "g2h1", false, true),
        ("Läufer auf f1", "r3k2r/8/8/8/8/8/8/R3KB1R w KQkq -", "", false, true),
        ("Springer auf g1", "r3k2r/8/8/8/8/8/8/R3K1NR w KQkq -", "", false, true),
        ("Springer auf b1", "r3k2r/8/8/8/8/8/8/RN2K2R w KQkq -", "", true, false),
        ("Dame auf d1", "r3k2r/8/8/8/8/8/8/R2QK2R w KQkq -", "", true, false),
        ("im Schach", "4r3/8/1k6/8/8/8/8/R3K2R w KQ -", "", false, false),
        ("über f1 hinweg", "5r2/8/1k6/8/8/8/8/R3K2R w KQ -", "", false, true),
        ("nach g1 hinein", "6r1/8/1k6/8/8/8/8/R3K2R w KQ -", "", false, true),
        ("über d1 hinweg", "3r4/8/1k6/8/8/8/8/R3K2R w KQ -", "", true, false),
        ("nach c1 hinein", "2r5/8/1k6/8/8/8/8/R3K2R w KQ -", "", true, false),
        // Nur der König darf kein bedrohtes Feld betreten, der Turm schon.
        ("b1 bedroht", "1r6/6k1/8/8/8/8/8/R3K2R w KQ -", "", true, true),
        ("Türme bedroht", "r6r/4k3/8/8/8/8/8/R3K2R w KQ -", "", true, true),
    ] {
        let mut game = from_fen(position);
        play(&mut game, moves);
        assert_eq!(game.to_move(), Color::White, "{name}");
        assert_eq!((can(&game, "e1g1"), can(&game, "e1c1")), (short, long), "{name}");
        let rejected = game.clone().play(ONE, step("e1g1")) == Err(IllegalMove::NotAllowed);
        assert_eq!(rejected, !short, "{name}");
    }

    let black = from_fen("r3k2r/8/8/8/8/8/8/R3K2R b KQkq -");
    assert!(can(&black, "e8g8") && can(&black, "e8c8"));
    let attacked = from_fen("r3k2r/8/8/8/8/8/8/R2RK3 b kq -");
    assert!(can(&attacked, "e8g8") && !can(&attacked, "e8c8"));
}

#[test]
fn en_passant_is_possible_only_immediately() {
    let mut game = played("e2e4 a7a6 e4e5 d7d5");
    let capture = game.legal_moves_from(sq("e5")).find(|reply| reply.to == sq("d6")).unwrap();
    assert!(capture.is_en_passant() && capture.is_capture());
    assert_eq!(capture.captured, Some((sq("d5"), PieceKind::Pawn)));

    let mut later = game.clone();
    play(&mut later, "h2h3 h7h6");
    assert_eq!(later.play(ONE, step("e5d6")), Err(IllegalMove::NotAllowed));

    play(&mut game, "e5d6");
    assert_eq!(game.last_move(), Some(capture));
    assert_eq!((game.piece(sq("d5")), game.piece(sq("e5"))), (None, None));
    assert_eq!(game.piece(sq("d6")), Some(Piece { color: Color::White, kind: PieceKind::Pawn }));
    assert_eq!(game.captured(Color::Black).collect::<Vec<_>>(), [PieceKind::Pawn]);
    round_trip(&game);

    // Ein Einzelschritt neben den Bauern erlaubt es nicht.
    let single = played("e2e4 d7d6 e4e5 d6d5");
    assert!(!can(&single, "e5d6"));
    // Schwarz schlägt ebenso, und zwar nach unten.
    let mut black = played("a2a3 d7d5 a3a4 d5d4 e2e4");
    play(&mut black, "d4e3");
    assert_eq!(black.last_move().unwrap().captured, Some((sq("e4"), PieceKind::Pawn)));
    assert_eq!(black.piece(sq("e4")), None);
    // Der Schlag darf den eigenen König nicht freilegen.
    let pinned = from_fen("8/8/8/KPp4r/8/8/8/7k w - c6");
    assert!(!can(&pinned, "b5c6") && can(&pinned, "b5b6"));
}

#[test]
fn a_pawn_on_the_last_rank_becomes_the_chosen_piece() {
    let start = from_fen("1n5k/P7/8/8/8/8/8/K7 w - -");
    let options: Vec<_> = start.legal_moves_from(sq("a7")).collect();
    assert_eq!(options.len(), 8);
    assert!(options.iter().all(|option| option.is_promotion() && option.piece == PieceKind::Pawn));
    assert_eq!(options.iter().filter(|option| option.is_capture()).count(), 4);
    for promotion in Promotion::ALL {
        for to in ["a8", "b8"] {
            let mut game = start.clone();
            let action =
                Action::Move(Move { from: sq("a7"), to: sq(to), promotion: Some(promotion) });
            game.play(ONE, action).unwrap();
            let piece = Piece { color: Color::White, kind: promotion.kind() };
            assert_eq!((game.piece(sq(to)), game.piece(sq("a7"))), (Some(piece), None));
            assert_eq!(game.last_move().unwrap().promotion, Some(promotion));
            round_trip(&game);
        }
    }
    // Die Wahl ist Pflicht, und nur ein Bauer auf der letzten Reihe hat sie.
    let mut game = start.clone();
    assert_eq!(game.play(ONE, step("a7a8")), Err(IllegalMove::NotAllowed));
    assert_eq!(game.play(ONE, step("a1b1q")), Err(IllegalMove::NotAllowed));
    assert_eq!(game, start);
    assert_eq!(played("e2e4 a7a6").play(ONE, step("e4e5q")), Err(IllegalMove::NotAllowed));

    // Die neue Figur wirkt sofort und zählt geschlagen als das, was sie war.
    let mut game = from_fen("7k/P7/8/8/8/8/8/K7 w - -");
    play(&mut game, "a7a8r");
    assert_eq!(game.check(), Some(sq("h8")));
    let mut game = from_fen("1r5k/P7/8/8/8/8/8/K7 w - -");
    let queens =
        |game: &Chess| game.captured(Color::White).filter(|&kind| kind == PieceKind::Queen).count();
    let (before, total) = (queens(&game), game.captured(Color::White).count());
    play(&mut game, "a7a8q b8a8");
    assert_eq!((queens(&game), game.captured(Color::White).count()), (before + 1, total + 1));

    let mut black = from_fen("7k/8/8/8/8/8/p7/7K b - -");
    play(&mut black, "a2a1n");
    assert_eq!(black.piece(sq("a1")), Some(Piece { color: Color::Black, kind: PieceKind::Knight }));
}

#[test]
fn too_little_material_is_a_draw() {
    let dead = Standing::Draw(DrawReason::InsufficientMaterial);
    for (name, position, drawn) in [
        ("nur Könige", "8/8/4k3/8/8/3K4/8/8 w - -", true),
        ("Springer", "8/8/4k3/8/8/3KN3/8/8 w - -", true),
        ("Läufer", "8/8/4k3/8/8/3Kb3/8/8 w - -", true),
        ("Läufer gleicher Felder", "5b2/8/4k3/8/8/3K4/8/2B5 w - -", true),
        ("Läufer verschiedener Felder", "2b5/8/4k3/8/8/3K4/8/2B5 w - -", false),
        ("zwei Springer", "8/8/4k3/8/8/3KNN2/8/8 w - -", false),
        ("Springer gegen Springer", "8/4n3/4k3/8/8/3KN3/8/8 w - -", false),
        ("Springer und Läufer", "8/8/4k3/8/8/3KNB2/8/8 w - -", false),
        ("Bauer", "8/8/4k3/8/8/3K4/3P4/8 w - -", false),
        ("Turm", "8/8/4k3/8/8/3K4/3R4/8 w - -", false),
        ("Dame", "8/8/4k3/8/8/3K4/3q4/8 w - -", false),
    ] {
        let game = from_fen(position);
        assert_eq!(game.standing() == dead, drawn, "{name}");
        assert_eq!(game.is_over(), drawn, "{name}");
    }

    let mut game = from_fen("8/8/4k3/8/8/3K4/4p3/8 w - -");
    play(&mut game, "d3e2");
    assert_eq!((game.standing(), game.status()), (dead, Status::Draw));
    assert_eq!(game.play(TWO, step("e6e5")), Err(IllegalMove::GameOver));
    round_trip(&game);
}

/// Hundert Halbzüge ohne Bauernzug und Schlagen, in denen sich keine Stellung
/// wiederholt: Der Turm betritt jedes Feld nur einmal, danach wandert der König.
fn fifty_quiet_moves() -> Vec<String> {
    let rook = ["a", "b", "c", "f", "g", "h"].into_iter().enumerate().flat_map(|(index, file)| {
        let ranks: Vec<u8> =
            if index % 2 == 0 { (1..=7).collect() } else { (1..=7).rev().collect() };
        ranks.into_iter().map(move |rank| format!("{file}{rank}"))
    });
    let king = ["e1", "e2", "e3", "e4", "e5", "d5", "c5", "b5", "a5", "a4"].map(String::from);
    let rook: Vec<_> = rook.collect();
    let white =
        rook.windows(2).chain(king.windows(2)).map(|pair| format!("{}{}", pair[0], pair[1]));
    let black = ["e8d8", "d8e8"].into_iter().cycle();
    black.zip(white).flat_map(|(black, white)| [black.to_owned(), white]).collect()
}

#[test]
fn fifty_moves_without_progress_are_a_draw() {
    let quiet = fifty_quiet_moves();
    assert_eq!(quiet.len(), 100);
    let mut game = from_fen("4k3/8/8/8/8/8/3P4/R3K3 w - -");
    play(&mut game, "d2d3");
    for text in &quiet[..99] {
        play(&mut game, text);
        assert_eq!(game.status(), Status::Turn(game.side(game.to_move())), "{text}");
    }
    assert_eq!(game.clock, 99);

    // Ein Bauernzug oder ein Schlag beginnt die Zählung neu.
    let mut pawn = game.clone();
    play(&mut pawn, "d3d4");
    assert_eq!((pawn.clock, pawn.is_over()), (0, false));

    play(&mut game, &quiet[99]);
    assert_eq!(game.standing(), Standing::Draw(DrawReason::FiftyMoves));
    assert_eq!(game.turn(), 101);
    assert_eq!(game.play(TWO, step("e8d8")), Err(IllegalMove::GameOver));

    // Länger wird die Aufzeichnung nie, und auch so bleibt sie klein.
    assert_eq!(game.record.moves.len(), MAX_RECORDED);
    assert!(round_trip(&game).len() <= SIZE_BOUND);
}

#[test]
fn mate_on_the_hundredth_half_move_still_wins() {
    let mut game = from_fen("7k/8/6K1/8/8/8/8/R7 w - -");
    game.clock = 99;
    play(&mut game, "a1a8");
    assert_eq!(
        game.standing(),
        Standing::Won { winner: Color::White, reason: WinReason::Checkmate }
    );
}

#[test]
fn the_third_occurrence_of_a_position_is_a_draw() {
    let mut game = played("g1f3 g8f6 f3g1 f6g8 g1f3 g8f6 f3g1");
    assert_eq!(game.status(), Status::Turn(TWO));
    play(&mut game, "f6g8");
    assert_eq!(game.standing(), Standing::Draw(DrawReason::Repetition));
    assert_eq!(game.status(), Status::Draw);
    assert_eq!(game.legal_moves(), []);
    assert_eq!(game.play(ONE, step("e2e4")), Err(IllegalMove::GameOver));
    round_trip(&game);

    // Wer am Zug ist, gehört zur Stellung.
    let white = fen("4k3/8/8/8/8/8/8/R3K3 w - -");
    let black = fen("4k3/8/8/8/8/8/8/R3K3 b - -");
    assert_ne!(
        white.repetition_key(&white.legal_moves()),
        black.repetition_key(&black.legal_moves())
    );
}

#[test]
fn castling_rights_distinguish_repeated_positions() {
    // Nach dem Ausflug der Türme stehen alle Steine wie nach dem ersten Zugpaar,
    // aber die kurze Rochade ist verloren.
    let mut game = played("g1f3 g8f6 h1g1 h8g8 g1h1 g8h8 f3g1 f6g8 g1f3 g8f6");
    assert_eq!(game.status(), Status::Turn(ONE));
    play(&mut game, "f3g1 f6g8 g1f3");
    assert_eq!(game.status(), Status::Turn(TWO));
    play(&mut game, "g8f6");
    assert_eq!(game.standing(), Standing::Draw(DrawReason::Repetition));
}

#[test]
fn en_passant_distinguishes_positions_only_if_the_capture_is_possible() {
    // Kein Bauer kann im Vorbeigehen schlagen: Die Stellung nach dem Doppelschritt
    // zählt als erstes Vorkommen.
    let mut game = played("e2e4 e7e5 g1f3 b8c6 f3g1 c6b8 g1f3 b8c6 f3g1");
    assert_eq!(game.status(), Status::Turn(TWO));
    play(&mut game, "c6b8");
    assert_eq!(game.standing(), Standing::Draw(DrawReason::Repetition));

    // Hier könnte Weiß auf d6 schlagen. Sobald das verfällt, ist es eine andere
    // Stellung, und erst deren drittes Vorkommen beendet die Partie.
    let mut game = played("e2e4 a7a6 e4e5 d7d5");
    assert!(can(&game, "e5d6"));
    play(&mut game, "g1f3 b8c6 f3g1 c6b8 b1c3 g8f6 c3b1 f6g8");
    assert_eq!(game.status(), Status::Turn(ONE));
    play(&mut game, "g1h3 g8h6 h3g1");
    assert_eq!(game.status(), Status::Turn(TWO));
    play(&mut game, "h6g8");
    assert_eq!(game.standing(), Standing::Draw(DrawReason::Repetition));
    round_trip(&game);

    // Ein Bauer steht bereit, aber gefesselt: Auch das ist keine Möglichkeit.
    let pinned = fen("8/8/8/KPp4r/8/8/8/7k w - c6");
    assert_eq!(pinned.repetition_key(&pinned.legal_moves()).en_passant, None);
    let free = fen("8/8/8/1Pp5/K7/8/8/7k w - c6");
    assert_eq!(free.repetition_key(&free.legal_moves()).en_passant, Some(sq("c6")));
}

#[test]
fn either_side_can_resign_at_any_time() {
    for (resigning, winner) in [(ONE, Color::Black), (TWO, Color::White)] {
        let mut game = played("e2e4 e7e5 g1f3");
        game.play(resigning, Action::Resign).unwrap();
        assert_eq!(game.standing(), Standing::Won { winner, reason: WinReason::Resignation });
        assert_eq!(game.status(), Status::Won(resigning.other()));
        assert_eq!(game.turn(), 4);
        assert_eq!(game.legal_moves(), []);
        assert_eq!(game.last_move().map(|last| last.to), Some(sq("f3")));
        assert_eq!(game.play(TWO, step("b8c6")), Err(IllegalMove::GameOver));
        assert_eq!(game.play(resigning.other(), Action::Resign), Err(IllegalMove::GameOver));
        round_trip(&game);
    }
    // Wer Weiß spielt, bestimmt allein der Beginn der Partie.
    let mut game = Chess::new(TWO);
    game.play(TWO, Action::Resign).unwrap();
    assert_eq!(game.status(), Status::Won(ONE));
    assert_eq!(
        game.standing(),
        Standing::Won { winner: Color::Black, reason: WinReason::Resignation }
    );
    round_trip(&game);
}

#[test]
fn illegal_moves_change_nothing() {
    let mut game = Chess::new(TWO);
    let before = game.clone();
    assert_eq!(game.play(ONE, step("e2e4")), Err(IllegalMove::NotYourTurn));
    assert_eq!(game.play(ONE, step("e7e5")), Err(IllegalMove::NotYourTurn));
    for illegal in ["e2e5", "e7e5", "e1e2", "a1a3", "g1g3", "e4e5", "e2e2", "d1d8", "c1h6"] {
        assert_eq!(game.play(TWO, step(illegal)), Err(IllegalMove::NotAllowed), "{illegal}");
    }
    assert_eq!(game, before);

    // Der König bleibt nicht im Schach stehen und zieht nicht hinein.
    let mut game = played("e2e4 f7f5 d1h5");
    let before = game.clone();
    assert_eq!(game.play(TWO, step("a7a6")), Err(IllegalMove::NotAllowed));
    assert_eq!(game.play(TWO, step("e8f7")), Err(IllegalMove::NotAllowed));
    assert_eq!(game, before);

    let mut mate = played("f2f3 e7e5 g2g4 d8h4");
    let before = mate.clone();
    assert_eq!(mate.play(ONE, step("e1f2")), Err(IllegalMove::GameOver));
    assert_eq!(mate.play(TWO, step("h4e1")), Err(IllegalMove::GameOver));
    assert_eq!(mate.play(ONE, Action::Resign), Err(IllegalMove::GameOver));
    assert_eq!(mate, before);
}

#[test]
fn the_shared_board_leaves_the_turn_to_chess() {
    use crate::{Board, BoardKind};

    let mut board = Board::new(BoardKind::Chess, TWO);
    assert_eq!((board.kind(), board.turn()), (BoardKind::Chess, 0));
    assert_eq!(board.status(), Some(Status::Turn(TWO)));
    let chess = |action| crate::Move::Chess(action);
    // Mitspieler 0 ist die erste Partei, und der Würfel spielt keine Rolle.
    let (one, two, die) = (0, 1, 1);
    assert_eq!(board.play(one, chess(step("e7e5")), die), Err(IllegalMove::NotYourTurn));
    assert_eq!(board.play(two, chess(step("e2e5")), die), Err(IllegalMove::NotAllowed));
    // Ein Zug aus einem anderen Spiel.
    assert_eq!(
        board.play(two, crate::Move::ConnectFour { column: 0 }, die),
        Err(IllegalMove::NotAllowed)
    );
    assert_eq!(board.turn(), 0);
    board.play(two, chess(step("e2e4")), die).unwrap();
    assert_eq!(board.status(), Some(Status::Turn(ONE)));
    // Aufgeben darf auch, wer nicht am Zug ist.
    board.play(two, chess(Action::Resign), die).unwrap();
    assert_eq!((board.status(), board.turn()), (Some(Status::Won(ONE)), 2));
    assert!(board.is_over());
    assert_eq!(board.play(one, chess(Action::Resign), die), Err(IllegalMove::GameOver));
    let bytes = postcard::to_stdvec(&board).unwrap();
    assert_eq!(postcard::from_bytes::<Board>(&bytes).unwrap(), board);
}

#[test]
fn captured_pieces_are_listed_per_color() {
    let game = played("e2e4 d7d5 e4d5 d8d5 b1c3 d5a2 a1a2");
    assert_eq!(game.captured(Color::White).collect::<Vec<_>>(), [PieceKind::Pawn; 2]);
    assert_eq!(
        game.captured(Color::Black).collect::<Vec<_>>(),
        [PieceKind::Pawn, PieceKind::Queen]
    );
    assert_eq!(game.pieces().count(), 28);
    assert_eq!(game.turn(), 7);
    round_trip(&game);
}

#[test]
fn games_survive_the_network_but_impossible_ones_do_not() {
    let game = played("e2e4 e7e5 g1f3 b8c6 f1b5 a7a6 b5c6 d7c6 e1g1 c8g4 h2h3 h7h5");
    let bytes = round_trip(&game);
    // Nur die Züge seit dem letzten Bauernzug werden übertragen.
    assert_eq!(game.record.moves, [request("h7h5")]);
    assert_eq!(game.turn(), 12);
    assert!(bytes.len() < 64, "{}", bytes.len());
    let copy = postcard::from_bytes::<Chess>(&bytes).unwrap();
    assert_eq!(copy.last_move(), game.last_move());
    assert_eq!(copy.legal_moves(), game.legal_moves());

    let valid = game.record.clone();
    let rejected = |record: &Record| {
        postcard::from_bytes::<Chess>(&postcard::to_stdvec(record).unwrap()).is_err()
    };
    assert!(!rejected(&valid));
    let with = |change: fn(&mut Record)| {
        let mut record = valid.clone();
        change(&mut record);
        record
    };
    assert!(rejected(&with(|record| record.moves.push(request("e1e2")))));
    assert!(rejected(&with(|record| record.moves = vec![request("g1h1"); 5000])));
    assert!(rejected(&with(|record| record.captured.white[0] += 1)));
    assert!(rejected(&with(|record| record.captured = Captured::default())));

    // Stellungen, auf denen die Regeln nicht aufgehen.
    let encoded = |change: fn(&mut Position)| {
        let mut position = Position::initial();
        change(&mut position);
        postcard::to_stdvec(&Setup::from(position)).unwrap()
    };
    let sound = |bytes: &[u8]| postcard::from_bytes::<Position>(bytes).is_ok();
    assert!(sound(&encoded(|_| {})));
    for (name, change) in [
        ("kein weißer König", (|position| position.squares[4] = None) as fn(&mut Position)),
        ("zwei weiße Könige", |position| position.squares[28] = position.squares[4]),
        ("kein schwarzer König", |position| position.squares[60] = position.squares[59]),
        ("Rochaderecht ohne Turm", |position| position.squares[0] = None),
        ("Bauer auf der Grundreihe", |position| position.squares.swap(1, 9)),
        ("neun Bauern", |position| position.squares[16] = position.squares[8]),
        ("Schlagen im Vorbeigehen ohne Doppelschritt", |position| {
            position.en_passant = Square::new(4, 2);
        }),
        ("Schlagen im Vorbeigehen auf der falschen Seite", |position| {
            position.en_passant = Square::new(4, 5);
        }),
        ("Schwarz im Schach, Weiß am Zug", |position| position.squares[52] = position.squares[3]),
    ] {
        assert!(!sound(&encoded(change)), "{name}");
    }
    // Ein halbes Byte kennt mehr Werte als Steine, das Byte der Rochade mehr als Rechte.
    let mut bytes = encoded(|_| {});
    bytes[0] = 0xD4;
    assert!(!sound(&bytes));
    let mut bytes = encoded(|_| {});
    assert_eq!(bytes[33], 0b1111);
    bytes[33] = 0b1_0000;
    assert!(!sound(&bytes));
}

#[test]
fn the_encoded_state_has_a_small_upper_bound() {
    // Jedes Feld der Aufzeichnung in seiner längsten Kodierung.
    let longest = Move { from: sq("h8"), to: sq("h8"), promotion: Some(Promotion::Knight) };
    let record = Record {
        first: TWO,
        start: fen("r3k2r/8/8/3pP3/8/8/8/R3K2R w KQkq d6"),
        plies: u16::MAX,
        captured: Captured { white: [u8::MAX; 5], black: [u8::MAX; 5] },
        moves: vec![longest; MAX_RECORDED],
        resigned: Some(Color::Black),
    };
    let size = postcard::to_stdvec(&record).unwrap().len();
    assert_eq!(size, 457);
    assert!(size <= SIZE_BOUND && SIZE_BOUND * 64 <= 32 * 1024);
}

#[test]
fn random_games_stay_small_and_consistent() {
    let mut finished = 0;
    for seed in 0..24 {
        let mut state = seed;
        let mut game = Chess::new(if seed % 2 == 0 { ONE } else { TWO });
        for ply in 1..=600 {
            let legal = game.legal_moves();
            let Some(&choice) = legal.get(random(&mut state) % legal.len().max(1)) else { break };
            assert_eq!(legal.iter().filter(|other| other.action() == choice.action()).count(), 1);
            game.play(game.side(game.to_move()), choice.action()).unwrap();

            assert_eq!(game.turn(), ply);
            assert_eq!(game.last_move(), Some(choice));
            assert!(game.record.moves.len() <= MAX_RECORDED && game.history.len() <= MAX_RECORDED);
            assert!(game.position.is_sound());
            for color in [Color::White, Color::Black] {
                let on_board = game.pieces().filter(|(_, piece)| piece.color == color).count();
                assert_eq!(on_board + game.captured(color).count(), 16);
            }
            assert!(postcard::to_stdvec(&game).unwrap().len() <= SIZE_BOUND);
            if ply % 32 == 0 {
                round_trip(&game);
            }
        }
        round_trip(&game);
        finished += usize::from(game.is_over());
    }
    assert!(finished > 0);
}

#[test]
fn garbage_from_the_network_never_panics() {
    /// Benutzt alles, was eine Darstellung aufruft.
    fn exercise(mut game: Chess) {
        let _ = (game.status(), game.standing(), game.turn(), game.check(), game.last_move());
        let _ = (game.pieces().count(), game.captured(Color::White).count());
        let _ = Square::all().map(|square| game.legal_moves_from(square).count()).sum::<usize>();
        if let Some(action) = game.legal_moves().first().map(|first| first.action()) {
            let _ = game.play(game.side(game.to_move()), action);
        }
        let _ = game.play(ONE, Action::Resign);
        let _ = postcard::to_stdvec(&game);
    }

    let mut state = 7;
    let mut accepted = 0;
    for length in 0..300 {
        let bytes: Vec<u8> = (0..length).map(|_| random(&mut state) as u8).collect();
        if let Ok(game) = postcard::from_bytes::<Chess>(&bytes) {
            exercise(game);
        }
    }
    // Zufall besteht die Prüfung fast nie; gültige Stände mit einem falschen Byte
    // kommen tiefer.
    for seed in 0..6 {
        let bytes = postcard::to_stdvec(&random_game(seed, 20 + 9 * seed as usize)).unwrap();
        for index in 0..bytes.len() {
            for value in [0, 1, bytes[index] ^ 1, bytes[index].wrapping_add(16), 0x7F, 0xFF] {
                let mut bytes = bytes.clone();
                bytes[index] = value;
                if let Ok(game) = postcard::from_bytes::<Chess>(&bytes) {
                    accepted += 1;
                    exercise(game);
                }
            }
        }
    }
    assert!(accepted > 0);
}
