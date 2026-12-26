//! Würfelrennen: Ablauf eines Bildes und Bedienung mit Maus und Tastatur.
//!
//! - [`layout`]: Kamera und wo Felder, Höfe und Würfel in der Welt liegen
//! - [`pieces`]: die Körper von Figur und Würfel
//! - [`render`]: Brett, Figuren, Würfel, Markierungen und was gerade unterwegs ist
//! - [`hud`]: Texte und Tafeln darüber

mod hud;
mod layout;
mod pieces;
mod render;

use lancenter_games::{
    Move,
    ludo::{Action, Change, Expected, LegalMove, Ludo, Place, Roll, Seat, SeatState, Standing},
};
use lancenter_net::{Group, GroupView, MatchId, MatchInfo};
use macroquad::prelude::*;

use self::{
    hud::Table,
    layout::Ray,
    pieces::DIE_SIZE,
    render::{Dice, Flight, Offer, Scenery, Shot, Travel, tone},
};
use crate::{
    scene::{Burst, Stage, palette},
    sound::Sound,
    ui::{State, Ui},
};

/// So lange wartet „Aufgeben“ auf den zweiten Druck.
const CONFIRM_SECONDS: f64 = 3.0;
/// So lange gilt ein eigener Auftrag als unterwegs. Kommt bis dahin kein neuer Stand,
/// war er verspätet, und der Spieler kann es noch einmal versuchen.
const PENDING_SECONDS: f64 = 2.0;
/// So lange bleibt ein Wurf liegen, mit dem niemand ziehen konnte, bevor der Würfel
/// zum Nächsten wandert: Sonst sähe man nicht, warum jemand aussetzt.
const HOLD_SECONDS: f64 = 2.1;
/// Schaltfläche unten links: „Aufgeben“ oder „Nochmal“.
const BUTTON: Rect = Rect::new(36.0, 660.0, 196.0, 44.0);

/// Was der Spieler in diesem Bild auf dem Brett tun kann und tut.
#[derive(Default)]
struct Turn {
    /// Züge, zwischen denen er wählt.
    moves: Vec<LegalMove>,
    /// Zug, auf dem Zeiger oder Tastatur stehen.
    chosen: Option<LegalMove>,
    /// Ob die Tastatur die Figur des gewählten Zugs einrahmt.
    cursor: bool,
    offer: Offer,
    /// Was er gerade ausgelöst hat.
    wish: Option<Action>,
}

#[derive(Default)]
pub(crate) struct LudoScreen {
    scenery: Scenery,
    /// Spiel und Zähler des Stands, die zuletzt gezeichnet wurden.
    shown: Option<(MatchId, u16)>,
    /// Der Stand davor: Wer aussteigt, dessen Figuren stehen nur noch dort.
    before: Option<Ludo>,
    /// Namen je Platz, so wie sie zuletzt am Brett saßen.
    names: [Option<String>; 4],
    dice: Option<Dice>,
    /// Wurf, mit dem niemand ziehen konnte, und bis wann er liegen bleibt.
    hold: Option<(Roll, f64)>,
    travel: Option<Travel>,
    flight: Option<Flight>,
    /// Figur, auf der die Tastatur steht.
    cursor: Option<u8>,
    /// Seit wann ein eigener Auftrag unterwegs ist.
    pending: Option<f64>,
    retire_asked: Option<f64>,
}

impl LudoScreen {
    /// `game` ist `None`, solange sich die Mitspieler sammeln.
    pub(crate) fn frame(
        &mut self,
        ui: &Ui,
        group: &Group,
        view: &GroupView,
        info: &MatchInfo,
        game: Option<&Ludo>,
    ) {
        let now = get_time();
        let player = info.seat(view.me);
        let mine = player.zip(game).and_then(|(player, game)| game.seat(player.id.0.into()));
        let bottom = viewpoint(mine);

        let mut stage = ui.stage();
        stage.begin(&layout::VIEW);
        let mut turn = Turn::default();
        if let Some(game) = game {
            self.follow(ui, &mut stage, info, game, mine);
            let playing = mine.filter(|&seat| game.state(seat) == SeatState::Playing);
            // Auch beim Warten und nach dem Ende angemeldet: Sonst spränge der Fokus auf
            // „Zurück“, und wer eben noch mit Eingabe zog, verließe damit das Spiel.
            if mine.is_some() {
                let board = ui.canvas("Spielbrett", layout::board_area(&stage));
                if let Some(seat) = playing.filter(|_| !game.is_over()) {
                    turn = self.interact(ui, &stage, game, seat, board);
                }
            }
            self.animate(ui, &mut stage, game, mine);
        } else {
            self.shown = None;
            self.dice = None;
        }
        let shot = Shot {
            game,
            bottom,
            time: now,
            movable: &turn.moves,
            chosen: turn.chosen,
            cursor: turn.cursor,
            travel: self.travel.as_ref(),
            flight: self.flight.as_ref(),
            dice: self.dice.as_ref(),
            offer: turn.offer,
            simple: stage.is_simple(),
        };
        self.scenery.draw(&mut stage, &shot);
        stage.end();
        drop(stage);

        let Some(game) = game else {
            if hud::gathering(ui, view, info) {
                group.begin_match();
            }
            return;
        };
        let table = Table { view, info, game, mine, bottom, names: &self.names };
        let passed = self.hold.map(|(roll, _)| roll);
        hud::headline(ui, &table, passed, hint(ui, &turn));
        hud::players(ui, &table);

        if let Some(action) = turn.wish {
            self.pending = Some(now);
            group.play(Move::Ludo(action));
        }
        let Some(seat) = mine else { return };
        if game.is_over() {
            // Allein gibt es keine Revanche.
            if ui.button(BUTTON, "Nochmal", info.players.len() >= 2) {
                group.rematch();
            }
            return;
        }
        if game.state(seat) != SeatState::Playing {
            return;
        }
        // Wie Esc fragt auch das Aufgeben nach: Es ist schnell aus Versehen gedrückt.
        let asked = self.retire_asked.is_some_and(|since| now - since < CONFIRM_SECONDS);
        let label = if asked { "Wirklich aufgeben?" } else { "Aufgeben" };
        if ui.button(BUTTON, label, true) {
            if asked {
                group.play(Move::Ludo(Action::Retire));
            }
            self.retire_asked = (!asked).then_some(now);
        }
    }

    /// Vergleicht den Stand mit dem zuletzt gezeichneten. Ein einzelner neuer Wurf
    /// oder Zug läuft ab; alles andere, etwa eine neue Partie, steht sofort da.
    fn follow(
        &mut self,
        ui: &Ui,
        stage: &mut Stage,
        info: &MatchInfo,
        game: &Ludo,
        mine: Option<Seat>,
    ) {
        let current = (info.id, game.step());
        if self.shown == Some(current) {
            return;
        }
        let now = get_time();
        let next = self
            .shown
            .is_some_and(|(shown, step)| shown == info.id && step.wrapping_add(1) == game.step());
        // In einer neuen Partie sitzen andere am Brett; in derselben bleibt der Name
        // dessen stehen, der gegangen ist.
        let same = self.shown.is_some_and(|(shown, step)| shown == info.id && step < game.step());
        let before = self.before.replace(game.clone());
        self.shown = Some(current);
        self.pending = None;
        self.retire_asked = None;
        self.cursor = None;
        // Was noch lief, steht jetzt an seinem Platz.
        self.travel = None;
        self.flight = None;
        self.hold = None;
        ui.animate();

        if !same {
            self.names = Default::default();
            // Wer „Nochmal“ gedrückt hat, stünde sonst auf „Aufgeben“ an derselben Stelle.
            ui.refocus();
        }
        for seat in game.seats() {
            if let (Some(player), Some(name)) =
                (hud::player(info, game, seat), self.names.get_mut(seat.index()))
            {
                *name = Some(player.name.to_string());
            }
        }
        let roll = game.last_roll();
        let Some(dice) = self.dice.as_mut().filter(|_| next) else {
            // Wer erst jetzt dazukommt, sieht alles schon liegen.
            let holder = game.to_move().or(roll.map(|roll| roll.seat)).unwrap_or(game.first());
            self.dice = Some(Dice::resting(holder, roll.map_or(1, |roll| roll.value)));
            return;
        };
        match (game.last_change(), roll, game.last_move()) {
            (Change::Roll, Some(roll), _) => {
                dice.throw(roll.seat, roll.value, game.step().into(), now);
                ui.speaker().play(Sound::DiceRolled, 1.0);
                if game.to_move() != Some(roll.seat) {
                    self.hold = Some((roll, now + HOLD_SECONDS));
                }
            }
            (Change::Move, _, Some(played)) => {
                let travel = Travel { played, since: now };
                self.flight = played.captured.map(|(seat, token)| Flight {
                    seat,
                    token,
                    from: played.to,
                    start: now + f64::from(travel.seconds()),
                    struck: false,
                });
                self.travel = Some(travel);
            }
            (Change::Retire, ..) => {
                // Die Figuren dessen, der aussteigt, lösen sich in Staub auf.
                let gone = game.retired().last().copied();
                let tokens = gone
                    .zip(before.as_ref())
                    .and_then(|(seat, before)| Some((seat, before.tokens(seat)?)));
                if let Some((seat, tokens)) = tokens {
                    for (token, place) in (0..).zip(tokens) {
                        let at = layout::spot(seat, token, place, viewpoint(mine)) + Vec3::Y * 0.4;
                        stage.burst(&Burst { count: 6, ..Burst::dust(at) });
                    }
                }
                let winner = game.ranking().first().copied().filter(|_| game.is_over());
                let sound = winner.map_or(Sound::Down, |winner| Sound::outcome(Some(winner), mine));
                ui.speaker().play(sound, 1.0);
            }
            _ => {}
        }
    }

    /// Maus und Tastatur, solange der Spieler dran ist.
    fn interact(&mut self, ui: &Ui, stage: &Stage, game: &Ludo, seat: Seat, board: State) -> Turn {
        let mut turn = Turn::default();
        let now = get_time();
        let bottom = seat;
        let Standing::Turn { seat: mover, expected } = game.standing() else { return turn };
        let settled =
            self.dice.is_some_and(|dice| dice.holder == seat && !dice.is_moving(now, bottom));
        if mover != seat || self.pending.is_some() || self.travel.is_some() || !settled {
            return turn;
        }
        let keyboard = ui.by_keyboard();
        match expected {
            Expected::Roll { .. } => {
                let spot = self.dice.map_or(Vec3::ZERO, |dice| dice.spot(bottom));
                let area = layout::die_area(stage, spot, DIE_SIZE * 1.3);
                let hovered = !keyboard && ui.hovered(area);
                turn.offer = if hovered { Offer::Hovered } else { Offer::Waiting };
                // Würfeln lässt sich nichts Falsches: Die Taste wirkt deshalb sofort, auch
                // wenn der Fokus bis eben nicht zu sehen war.
                let keys = [KeyCode::Space, KeyCode::Enter, KeyCode::KpEnter];
                let pressed = board.focused && keys.into_iter().any(is_key_pressed);
                if ui.clicked(area) || pressed {
                    turn.wish = Some(Action::Roll);
                }
            }
            Expected::Move => {
                turn.moves.extend(game.legal_moves());
                // Bei nur einem Zug steht fest, was geschieht: Er ist schon zu sehen.
                let only = match turn.moves.as_slice() {
                    &[only] => Some(only),
                    _ => None,
                };
                if keyboard {
                    if board.focused {
                        turn.chosen = self.step_cursor(stage, &turn.moves, bottom);
                        turn.cursor = turn.chosen.is_some();
                    }
                    turn.chosen = turn.chosen.or(only);
                    if board.activated {
                        turn.wish = turn.chosen.map(|chosen| Action::Move { token: chosen.token });
                    }
                } else {
                    let ray = Ray::through(stage, ui.pointer());
                    let aimed = ray.and_then(|ray| self.scenery.aimed(ray, &turn.moves, bottom));
                    turn.chosen = aimed.or(only);
                    let anywhere = only.filter(|_| ui.hovered(layout::board_area(stage)));
                    if is_mouse_button_pressed(MouseButton::Left) {
                        turn.wish =
                            aimed.or(anywhere).map(|chosen| Action::Move { token: chosen.token });
                    }
                }
            }
        }
        turn
    }

    /// Bewegt die Auswahl der Tastatur durch die Figuren, die ziehen können, von links
    /// nach rechts, so wie man sie sieht.
    fn step_cursor(
        &mut self,
        stage: &Stage,
        moves: &[LegalMove],
        bottom: Seat,
    ) -> Option<LegalMove> {
        let across = |legal: &LegalMove| {
            let at = layout::spot(legal.seat, legal.token, legal.from, bottom);
            stage.project(at).map_or(0.0, |point| point.x)
        };
        let mut order: Vec<_> = moves.iter().collect();
        order.sort_by(|a, b| across(a).total_cmp(&across(b)));
        let place =
            self.cursor.and_then(|token| order.iter().position(|legal| legal.token == token));
        // Die Taste, die den Rahmen erst erscheinen lässt, bewegt ihn noch nicht.
        let place = match place {
            Some(place) if is_key_pressed(KeyCode::Right) => (place + 1) % order.len(),
            Some(place) if is_key_pressed(KeyCode::Left) => (place + order.len() - 1) % order.len(),
            Some(place) => place,
            None => 0,
        };
        let chosen = order.get(place).map(|&&legal| legal);
        self.cursor = chosen.map(|legal| legal.token);
        chosen
    }

    /// Lässt laufen, was sich bewegt, und löst aus, was dabei geschieht.
    fn animate(&mut self, ui: &Ui, stage: &mut Stage, game: &Ludo, mine: Option<Seat>) {
        let bottom = viewpoint(mine);
        let now = get_time();
        if self.pending.is_some_and(|since| now - since > PENDING_SECONDS) {
            self.pending = None;
        }
        if self.hold.is_some_and(|(_, until)| now >= until) {
            self.hold = None;
        }
        if let Some(travel) = self.travel.filter(|travel| travel.is_over(now)) {
            self.travel = None;
            arrive(stage, game, travel.played, bottom);
            if travel.played.captured.is_none() {
                ui.speaker().play(Sound::PiecePlaced, 1.0);
            }
            let seat = travel.played.seat;
            if game.state(seat) == SeatState::Finished {
                // Wer selbst schon im Ziel ist, hat gegen spätere Ankömmlinge nicht verloren.
                let racing =
                    mine.filter(|&mine| mine == seat || game.state(mine) == SeatState::Playing);
                ui.speaker().play(Sound::outcome(Some(seat), racing), 1.0);
            }
        }
        if let Some(flight) = &mut self.flight {
            if now >= flight.start && !std::mem::replace(&mut flight.struck, true) {
                let at =
                    layout::spot(flight.seat, flight.token, flight.from, bottom) + Vec3::Y * 0.4;
                if !stage.is_simple() {
                    stage.burst(&Burst { count: 10, ..Burst::dust(at) });
                }
                let sparks = Burst::sparks(at, tone(flight.seat));
                stage.burst(&Burst { count: 12, speed: 3.2, size: 0.15, ..sparks });
                stage.shake(0.14);
                ui.speaker().play(Sound::PieceCaptured, 1.0);
            }
            if flight.is_over(now) {
                self.flight = None;
            }
        }
        let busy = self.travel.is_some() || self.hold.is_some();
        let Some(dice) = &mut self.dice else { return };
        // Der Würfel wandert zu dem, der als Nächster würfelt, sobald alle gesehen
        // haben, was der Wurf davor bewirkt hat.
        if let (false, Some(seat)) = (busy, game.to_move()) {
            dice.hand(seat, now);
        }
        if busy || self.flight.is_some() || dice.is_moving(now, bottom) {
            ui.animate();
        }
    }
}

/// Der Platz, der unten zu sehen ist. Zuschauer sehen das Brett wie der erste.
fn viewpoint(mine: Option<Seat>) -> Seat {
    mine.unwrap_or(Seat::One)
}

/// Eine Figur ist angekommen: In der Zielreihe sprühen Funken, und mehr davon, wenn
/// damit alle vier im Ziel sind.
fn arrive(stage: &mut Stage, game: &Ludo, played: LegalMove, bottom: Seat) {
    if !matches!(played.to, Place::Home(_)) || game.tokens(played.seat).is_none() {
        return;
    }
    let color = palette::mix(tone(played.seat), WHITE, 0.25);
    let at = layout::spot(played.seat, played.token, played.to, bottom) + Vec3::Y * 0.9;
    if game.state(played.seat) == SeatState::Finished {
        let sparks =
            Burst { count: 30, speed: 5.0, lift: 3.4, life: 1.0, ..Burst::sparks(at, color) };
        stage.burst(&sparks);
        if !stage.is_simple() {
            stage.burst(&Burst { count: 14, speed: 2.2, ..Burst::sparks(at, WHITE) });
        }
    } else {
        stage.burst(&Burst { count: 12, speed: 3.0, size: 0.14, ..Burst::sparks(at, color) });
    }
}

/// Hinweis unter der Überschrift: was der Spieler jetzt tun kann.
fn hint(ui: &Ui, turn: &Turn) -> Option<&'static str> {
    let keyboard = ui.by_keyboard();
    match (turn.offer != Offer::No, turn.moves.len(), keyboard) {
        (true, _, true) => Some("Leertaste oder Eingabe würfelt"),
        (true, _, false) => Some("Klick auf den Würfel oder Leertaste"),
        (false, 0, _) => None,
        (false, 1, true) => Some("Nur diese Figur kann ziehen: Eingabe"),
        (false, 1, false) => Some("Nur diese Figur kann ziehen: Klick aufs Brett"),
        (false, _, true) => Some("← → wählt eine Figur, Eingabe zieht"),
        (false, _, false) => Some("Klick auf eine der markierten Figuren"),
    }
}
