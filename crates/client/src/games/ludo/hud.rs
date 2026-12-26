//! Texte und Tafeln über dem Brett: wer dran ist, die Spieler in ihren Ecken, und
//! die Runde, die sich vor der Partie sammelt.

use lancenter_games::ludo::{Change, Expected, Ludo, Place, Roll, SIX, Seat, SeatState, Standing};
use lancenter_net::{GroupView, MatchInfo, Presence, Seat as Player};
use macroquad::{color::Color as Tone, prelude::*};

use super::{layout, render::tone};
use crate::{
    scene::palette::{self, FIELD, GOOD, MUTED, TEXT, WARNING},
    ui::{Align, Ui},
};

/// Größe der Tafel eines Spielers.
const CARD: Vec2 = Vec2::new(196.0, 104.0);
/// Schaltfläche, mit der der Starter die Partie beginnt.
const BEGIN: Rect = Rect::new(540.0, 0.0, 200.0, 46.0);

/// Wer spielt und wie es steht.
pub(super) struct Table<'a> {
    pub view: &'a GroupView,
    pub info: &'a MatchInfo,
    pub game: &'a Ludo,
    /// Der eigene Platz; `None` für Zuschauer.
    pub mine: Option<Seat>,
    /// Platz, der unten sitzt.
    pub bottom: Seat,
    /// Namen je Platz, so wie sie zuletzt am Brett saßen: Wer gegangen ist, steht
    /// nicht mehr in der Liste der Mitspieler.
    pub names: &'a [Option<String>; 4],
}

impl Table<'_> {
    fn player(&self, seat: Seat) -> Option<&Player> {
        player(self.info, self.game, seat)
    }

    fn name(&self, seat: Seat) -> &str {
        let kept = self.names.get(seat.index()).and_then(Option::as_deref);
        self.player(seat).map(|player| player.name.as_str()).or(kept).unwrap_or("?")
    }

    /// Ob die Verbindung zu diesem Spieler gerade fehlt.
    fn is_away(&self, seat: Seat) -> bool {
        let member =
            self.player(seat).and_then(Player::member).and_then(|member| self.view.member(member));
        member.is_some_and(|member| !matches!(member.presence, Presence::Me | Presence::Online(_)))
    }
}

/// Mitspieler, der auf einem Platz der Partie sitzt.
pub(super) fn player<'a>(info: &'a MatchInfo, game: &Ludo, seat: Seat) -> Option<&'a Player> {
    let number = game.player(seat)?;
    info.players.iter().find(|player| usize::from(player.id.0) == number)
}

/// Überschrift und ein Hinweis darunter. `passed` ist ein Wurf, mit dem niemand
/// ziehen konnte und der deshalb noch einen Moment stehen bleibt.
pub(super) fn headline(ui: &Ui, table: &Table, passed: Option<Roll>, hint: Option<&str>) {
    let game = table.game;
    let you = |seat: Seat| Some(seat) == table.mine;
    let waiting =
        game.seats().find(|&seat| game.state(seat) == SeatState::Playing && table.is_away(seat));
    let (text, color) = match game.standing() {
        Standing::Over => match game.ranking().first() {
            Some(&winner) if you(winner) => ("Du hast gewonnen!".to_owned(), GOOD),
            Some(&winner) => (format!("{} hat gewonnen", table.name(winner)), TEXT),
            None => ("Die Partie ist beendet".to_owned(), TEXT),
        },
        Standing::Turn { .. } if waiting.is_some() => {
            let name = waiting.map_or("?", |seat| table.name(seat));
            (format!("Verbindung zu {name} unterbrochen, einen Moment …"), WARNING)
        }
        Standing::Turn { .. } if passed.is_some_and(|roll| you(roll.seat)) => {
            let value = passed.map_or(0, |roll| roll.value);
            (format!("Eine {value}: keine Figur kann ziehen"), WARNING)
        }
        Standing::Turn { seat, expected } => {
            let stuck = passed.map(|roll| {
                let name = table.name(roll.seat);
                format!("{name} würfelt eine {}: keine Figur kann ziehen", roll.value)
            });
            let text = stuck.unwrap_or_else(|| {
                let name = table.name(seat);
                let (rolls, moves) = if you(seat) {
                    ("Du würfelst".to_owned(), "Du ziehst".to_owned())
                } else {
                    (format!("{name} würfelt"), format!("{name} zieht"))
                };
                match (expected, game.last_roll()) {
                    (Expected::Move, Some(roll)) => format!("{moves} mit der {}", roll.value),
                    (Expected::Move, None) => moves,
                    (Expected::Roll { attempts }, _) => {
                        format!("{rolls}{}", attempts_left(game, seat, attempts))
                    }
                }
            });
            (text, if you(seat) && passed.is_none() { GOOD } else { TEXT })
        }
    };
    ui.text(&text, 640.0, 50.0, 28.0, color, Align::Center);
    if let Some(hint) = hint {
        ui.text(hint, 640.0, 76.0, 15.0, MUTED, Align::Center);
    }
}

/// Zusatz zur Überschrift: wie oft der Platz noch würfeln darf und warum.
fn attempts_left(game: &Ludo, seat: Seat, attempts: u8) -> &'static str {
    let own = game.last_roll().filter(|roll| roll.seat == seat);
    // Hat der Platz eben schon gewürfelt und ist wieder dran, war es ein Fehlversuch
    // oder eine Sechs.
    let again = own.filter(|_| game.last_change() != Change::Retire);
    match (attempts, again.map(|roll| roll.value)) {
        (_, Some(SIX)) => " noch einmal",
        (1, Some(_)) => ": letzter Versuch",
        (2, _) => ": noch zwei Versuche",
        (1, None) => "",
        _ => ": drei Versuche für eine Sechs",
    }
}

/// Tafel des Spielers in einer Ecke des Bretts, gezählt wie in [`layout::corner`].
fn card(corner: usize) -> Rect {
    let x = if corner < 2 { 36.0 } else { 1280.0 - 36.0 - CARD.x };
    let y = if matches!(corner, 0 | 3) { 532.0 } else { 100.0 };
    Rect::new(x, y, CARD.x, CARD.y)
}

/// Die Tafeln aller Spieler, jede in der Ecke ihres Hofs.
pub(super) fn players(ui: &Ui, table: &Table) {
    let game = table.game;
    for seat in game.seats() {
        let area = card(layout::corner(seat, table.bottom));
        let color = tone(seat);
        let state = game.state(seat);
        let retired = state == SeatState::Retired;
        ui.card(area);
        if game.to_move() == Some(seat) {
            ui.outline(area, color);
        }
        let faded = palette::mix(color, FIELD, 0.7);
        ui.dot(vec2(area.x + 22.0, area.y + 26.0), if retired { faded } else { color });
        let name = ui.shortened(table.name(seat), CARD.x - 52.0, 17.0);
        let ink = if retired { MUTED } else { TEXT };
        ui.text(&name, area.x + 38.0, area.y + 32.0, 17.0, ink, Align::Left);

        let own = Some(seat) == table.mine;
        let (note, ink) = match (state, game.place(seat)) {
            (SeatState::Retired, _) => ("ausgestiegen".to_owned(), MUTED),
            (_, Some(place)) => (format!("{place}. Platz"), if place == 1 { GOOD } else { TEXT }),
            _ if table.is_away(seat) => ("nicht erreichbar".to_owned(), WARNING),
            _ if own => ("du".to_owned(), MUTED),
            _ => (String::new(), MUTED),
        };
        let note = if own && note != "du" { format!("{note} · du") } else { note };
        ui.text(&note, area.x + 16.0, area.y + 56.0, 14.0, ink, Align::Left);

        let home = |place: &Place| matches!(place, Place::Home(_));
        let arrived =
            game.tokens(seat).map_or(0, |tokens| tokens.iter().filter(|p| home(p)).count());
        for token in 0..4u8 {
            let at = vec2(area.x + 22.0 + 17.0 * f32::from(token), area.y + 80.0);
            ui.dot(at, if usize::from(token) < arrived { color } else { faded });
        }
        if !retired {
            let label = format!("{arrived}/4 im Ziel");
            ui.text(&label, area.right() - 16.0, area.y + 85.0, 14.0, MUTED, Align::Right);
        }
    }
}

/// Die Runde vor der Partie: wer schon da ist, und für den Starter die Schaltfläche
/// zum Beginnen. Liefert, ob er sie gedrückt hat.
pub(super) fn gathering(ui: &Ui, view: &GroupView, info: &MatchInfo) -> bool {
    const ROW: f32 = 34.0;
    let hosting = info.starter() == Some(view.me);
    let seated = info.seat(view.me).is_some();
    let count = info.players.len();
    let enough = count >= 2;
    let headline = match (hosting, enough) {
        (true, true) => "Alle da? Dann kann es losgehen",
        (true, false) => "Warte auf jemanden, der mitspielt …",
        (false, _) => "Gleich geht es los",
    };
    ui.text(
        headline,
        640.0,
        50.0,
        28.0,
        if hosting && enough { GOOD } else { TEXT },
        Align::Center,
    );

    let rows = 4.0;
    let area = Rect::new(440.0, 196.0, 400.0, 168.0 + ROW * rows);
    ui.card(area);
    ui.text("Würfelrennen", area.center().x, area.y + 40.0, 24.0, TEXT, Align::Center);
    let seats = format!("{count} von 4 Plätzen besetzt");
    ui.text(&seats, area.center().x, area.y + 64.0, 14.0, MUTED, Align::Center);
    // Die Farben, die jeder bekäme, wenn es jetzt losginge.
    let colors = Seat::table(count.max(2)).unwrap_or(&Seat::ALL);
    for row in 0..4usize {
        let y = area.y + 104.0 + ROW * row as f32;
        let line = Rect::new(area.x + 24.0, y - 23.0, area.w - 48.0, ROW - 4.0);
        ui.panel(line, FIELD);
        let Some(player) = info.players.get(row) else {
            ui.text("noch frei", line.x + 40.0, y, 16.0, MUTED, Align::Left);
            continue;
        };
        let color: Tone = colors.get(row).map_or(MUTED, |&seat| tone(seat));
        ui.dot(vec2(line.x + 20.0, y - 6.0), color);
        let name = ui.shortened(player.name.as_str(), 230.0, 17.0);
        ui.text(&name, line.x + 40.0, y, 17.0, TEXT, Align::Left);
        let note = match (player.member() == Some(view.me), row == 0) {
            (true, _) => "du",
            (false, true) => "hat gestartet",
            (false, false) => "",
        };
        ui.text(note, line.right() - 14.0, y, 14.0, MUTED, Align::Right);
    }
    let below = area.y + 104.0 + ROW * rows;
    if hosting {
        let button = Rect { y: below - 4.0, ..BEGIN };
        return ui.button(button, "Los geht's", enough);
    }
    let starter = info.players.first().map_or("?", |player| player.name.as_str());
    let hint = if seated {
        format!("{starter} beginnt, sobald alle da sind")
    } else {
        format!("{starter} beginnt gleich; mitspielen kann, wer vorher dazukommt")
    };
    ui.text(&hint, area.center().x, below + 24.0, 15.0, MUTED, Align::Center);
    false
}
