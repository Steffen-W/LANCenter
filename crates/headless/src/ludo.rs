//! Der Testspieler beim Würfelrennen: beginnt die eigene Partie, sobald genug da sind,
//! und tut dann, was die Regeln vorschlagen.

use lancenter_games::{
    BoardKind, Move,
    ludo::{Expected, Ludo, Place, Seat, Standing},
};
use lancenter_net::{GroupView, MatchId, MatchInfo};
use lancenter_realtime::TICK_RATE;

/// Abstand zwischen zwei Aufträgen des Testspielers, damit man zusehen kann.
pub(crate) const PACE: u32 = TICK_RATE * 3 / 4;
/// So lange wartet der Starter nach dem letzten Zugang auf weitere Mitspieler.
const GATHER_TICKS: u32 = 3 * TICK_RATE;

/// Wie viele sich gesammelt haben und seit wann es so viele sind.
#[derive(Default)]
pub(crate) struct Gathering(Option<(MatchId, usize, u32)>);

impl Gathering {
    /// Ob der Testspieler die Partie jetzt beginnen soll: als Starter, wenn alle Plätze
    /// besetzt sind oder zu den mindestens zweien eine Weile niemand mehr kam.
    pub(crate) fn is_complete(&mut self, view: &GroupView, info: &MatchInfo, tick: u32) -> bool {
        let players = info.players.len();
        let since = match self.0 {
            Some((id, count, since)) if id == info.id && count == players => since,
            _ => tick,
        };
        self.0 = Some((info.id, players, since));
        let waited = tick.wrapping_sub(since) >= GATHER_TICKS;
        info.starter() == Some(view.me)
            && players >= 2
            && (waited || players == BoardKind::Ludo.max_players())
    }
}

/// Der vorgeschlagene Auftrag, wenn der Mitspieler mit dieser Nummer am Zug ist.
pub(crate) fn choose(game: &Ludo, player: usize) -> Option<Move> {
    let turn = game.to_move().and_then(|seat| game.player(seat));
    game.suggest().filter(|_| turn == Some(player)).map(Move::Ludo)
}

/// Stand der Partie in einer Zeile.
pub(crate) fn status(game: Option<&Ludo>, info: &MatchInfo) -> String {
    let Some(game) = game else {
        return format!("Würfelrennen, {} warten auf den Beginn", info.players.len());
    };
    let name = |seat: Seat| {
        let player = game.player(seat);
        let taken = info.players.iter().find(|taken| Some(usize::from(taken.id.0)) == player);
        taken.map_or_else(|| format!("Platz {}", seat.index() + 1), |taken| taken.name.to_string())
    };
    let roll = game.last_roll().map_or_else(String::new, |roll| format!(", Wurf {}", roll.value));
    let standing = match game.standing() {
        Standing::Turn { seat, expected: Expected::Roll { attempts } } => {
            format!("{} würfelt ({attempts}×)", name(seat))
        }
        Standing::Turn { seat, expected: Expected::Move } => format!("{} zieht", name(seat)),
        Standing::Over => {
            let ranking: Vec<_> = game.ranking().into_iter().map(name).collect();
            format!("beendet: {}", ranking.join(", "))
        }
    };
    let home = |seat| {
        let tokens = game.tokens(seat).into_iter().flatten();
        tokens.filter(|place| matches!(place, Place::Home(_))).count().to_string()
    };
    let home: Vec<_> = game.seats().map(home).collect();
    format!("Würfelrennen, Schritt {}, {standing}{roll}, im Ziel: {}", game.step(), home.join("/"))
}
