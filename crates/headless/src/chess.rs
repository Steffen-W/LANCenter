//! Der Testspieler am Schachbrett: zieht zufällig, aber so, dass die Partie vorankommt.

use std::collections::VecDeque;

use lancenter_games::chess::{Action, Chess, Color, LegalMove, Promotion, Standing};

/// Züge, die der Testspieler der Reihe nach spielt, bevor er zufällig weiterzieht, in
/// der Schreibweise „e7e5“ oder mit Umwandlung „e7e8q“. So lassen sich bestimmte
/// Stellungen gezielt herbeiführen.
#[derive(Default)]
pub(crate) struct Script(VecDeque<String>);

impl Script {
    pub(crate) fn parse(moves: &str) -> Self {
        Self(moves.split(',').map(str::to_owned).collect())
    }

    /// Der nächste Zug der Liste, wenn er gerade erlaubt ist, sonst ein zufälliger.
    pub(crate) fn next(&mut self, game: &Chess, tick: u32) -> Option<Action> {
        let wanted = self.0.pop_front();
        let written = |legal: &LegalMove| {
            let piece = legal.promotion.map(|promotion| match promotion {
                Promotion::Queen => "q",
                Promotion::Rook => "r",
                Promotion::Bishop => "b",
                Promotion::Knight => "n",
            });
            format!("{}{}{}", legal.from, legal.to, piece.unwrap_or_default())
        };
        let scripted = game.legal_moves().iter().find(|&legal| Some(written(legal)) == wanted);
        scripted.map(|legal| legal.action()).or_else(|| choose(game, tick))
    }
}

/// Irgendein erlaubter Zug, abhängig vom Zeitpunkt. Wer schlägt oder Schach bietet,
/// wird öfter gewählt: Sonst zögen beide endlos umher.
fn choose(game: &Chess, tick: u32) -> Option<Action> {
    let weight = |legal: &LegalMove| {
        let mut after = game.clone();
        let checks = after.play(game.side(game.to_move()), legal.action()).is_ok()
            && after.check().is_some();
        1 + 4 * u32::from(legal.is_capture()) + 2 * u32::from(checks)
    };
    let weights: Vec<_> = game.legal_moves().iter().map(weight).collect();
    // Nur gut gemischt, nicht zufällig: Der Zeitpunkt des Zugs schwankt von selbst.
    let mixed = tick.wrapping_mul(0x9E37_79B9) ^ tick.rotate_left(13);
    let mut pick = mixed.checked_rem(weights.iter().sum())?;
    for (legal, weight) in game.legal_moves().iter().zip(weights) {
        if pick < weight {
            return Some(legal.action());
        }
        pick -= weight;
    }
    None
}

/// Stand der Partie in einer Zeile.
pub(crate) fn status(game: &Chess) -> String {
    let name = |color| match color {
        Color::White => "Weiß",
        Color::Black => "Schwarz",
    };
    let standing = match game.standing() {
        Standing::Turn(color) if game.check().is_some() => format!("{} im Schach", name(color)),
        Standing::Turn(color) => format!("{} am Zug", name(color)),
        Standing::Won { winner, reason } => format!("{} gewinnt ({reason:?})", name(winner)),
        Standing::Draw(reason) => format!("Remis ({reason:?})"),
    };
    let lost = |color| game.captured(color).count();
    format!(
        "Schach, Zug {}, {standing}, geschlagen: {} weiße, {} schwarze",
        game.turn(),
        lost(Color::White),
        lost(Color::Black)
    )
}
