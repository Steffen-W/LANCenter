//! Schach: Ablauf eines Bildes und Bedienung mit Maus und Tastatur.
//!
//! - [`layout`]: Kamera, Umrechnung zwischen Feldern und Welt, Strahl des Zeigers
//! - [`pieces`]: die Körper der Figuren
//! - [`render`]: Brett, Figuren, Markierungen und laufende Züge
//! - [`hud`]: Texte und Tafeln darüber

mod hud;
mod layout;
mod pieces;
mod render;

use lancenter_games::{
    Move,
    chess::{self, Action, Chess, Color, LegalMove, Piece, Promotion, Square, Standing},
};
use lancenter_net::{Group, GroupView, MatchId, MatchInfo};
use macroquad::{color::Color as Tone, prelude::*};

use self::{
    hud::{CHOICES, Table},
    layout::Ray,
    render::{Scenery, Shot, Travel},
};
use crate::{
    scene::{
        Burst, Spring, Stage,
        palette::{self, EBONY_TRIM, IVORY, WARNING},
    },
    sound::Sound,
    ui::{State, Ui},
};

/// So lange wartet „Aufgeben“ auf den zweiten Druck.
const CONFIRM_SECONDS: f64 = 3.0;
/// So lange bleibt ein eigener Zug stehen, bis der neue Stand da sein muss. Kommt
/// keiner, war der Zug verspätet und die Figur kehrt zurück.
const PENDING_SECONDS: f64 = 2.0;
/// So weit muss sich die Maus mit gedrückter Taste bewegen, damit sie die Figur trägt.
const DRAG_DISTANCE: f32 = 6.0;
/// Dauer, in der eine geschlagene Figur neben dem Brett erscheint und in der ein
/// König umstürzt.
const APPEAR_SECONDS: f64 = 0.3;
const TOPPLE_SECONDS: f64 = 0.55;
/// Schaltfläche unten links: „Aufgeben“ oder „Nochmal“.
const BUTTON: Rect = Rect::new(36.0, 660.0, 196.0, 44.0);

/// Die Maustaste ist auf einer eigenen Figur gedrückt.
#[derive(Debug, Clone, Copy)]
struct Grab {
    origin: Vec2,
    /// Ob die Maus die Figur trägt, statt sie nur anzuklicken.
    dragging: bool,
    /// Ob die Figur schon vorher gewählt war: Dann hebt der Klick die Auswahl auf.
    was_selected: bool,
}

/// Ein Bauer erreicht die letzte Reihe, und der Spieler wählt die neue Figur.
#[derive(Debug, Clone, Copy)]
struct Choosing {
    from: Square,
    to: Square,
    /// Feld der Auswahl, auf dem Zeiger oder Tastatur stehen.
    choice: Option<usize>,
    dropped: bool,
}

/// Eigener Zug, auf den die Antwort noch aussteht.
#[derive(Debug, Clone, Copy)]
struct Pending {
    request: chess::Move,
    since: f64,
    /// Ob die Maus die Figur aufs Zielfeld getragen hat: Dann steht sie dort schon.
    dropped: bool,
}

#[derive(Default)]
pub(crate) struct ChessScreen {
    scenery: Scenery,
    /// Spiel und Zahl der Züge, die zuletzt gezeichnet wurden.
    shown: Option<(MatchId, u16)>,
    selected: Option<Square>,
    /// Züge der gewählten Figur.
    targets: Vec<LegalMove>,
    /// Wie weit die gewählte Figur angehoben ist.
    lift: Spring,
    grab: Option<Grab>,
    /// Feld, auf dem die Tastatur steht.
    cursor: Option<Square>,
    choosing: Option<Choosing>,
    pending: Option<Pending>,
    travel: Option<Travel>,
    /// Zuletzt geschlagene Figur und seit wann sie neben dem Brett erscheint.
    fresh: Option<(Piece, f64)>,
    /// Farbe des Verlierers und wann sein König umstürzt.
    toppled: Option<(Color, f64)>,
    resign_asked: Option<f64>,
    /// Klang zum neuen Stand, bis der Zug dorthin gelaufen ist.
    announcement: Option<Sound>,
}

impl ChessScreen {
    pub(crate) fn frame(
        &mut self,
        ui: &Ui,
        group: &Group,
        view: &GroupView,
        info: &MatchInfo,
        game: &Chess,
    ) {
        let now = get_time();
        let mine = info.side(view.me).map(|side| game.color(side));
        // Zuschauer sehen das Brett wie Weiß.
        let bottom = mine.unwrap_or(Color::White);
        self.follow(ui, info.id, game, mine);
        let ready = info.is_full();
        let over = game.is_over();
        let my_turn = ready && !over && mine == Some(game.to_move());

        let mut stage = ui.stage();
        stage.begin(&layout::VIEW);
        let mut wish = None;
        let mut hovered = None;
        let mut slots = None;
        let mut cursor = None;
        // Auch beim Warten angemeldet, damit der Fokus nicht auf „Zurück“ springt.
        if mine.is_some() && !over {
            let board = ui.canvas("Spielbrett", layout::board_area(&stage));
            let keyboard = ui.by_keyboard().then_some(board);
            if !my_turn || self.pending.is_some() {
                self.grab = None;
            } else if let Some(choosing) = self.choosing {
                let areas = hud::choice_slots(&stage, choosing.to, bottom);
                wish = self.choose(ui, game, &areas, keyboard);
                slots = Some(areas);
            } else {
                (wish, hovered) = self.interact(ui, &stage, game, bottom, keyboard);
            }
            if ui.by_keyboard() && board.focused {
                cursor = self.cursor;
            }
        }
        self.animate(ui, &mut stage, bottom);

        let held = self.held(ui, &stage, game, bottom);
        let shot = Shot {
            game,
            bottom,
            time: now,
            selected: self.selected,
            targets: &self.targets,
            lift: self.lift.value,
            held,
            movable: my_turn
                && self.selected.is_none()
                && self.pending.is_none()
                && self.travel.is_none(),
            hovered,
            cursor,
            travel: self.travel.as_ref(),
            fresh: self
                .fresh
                .map(|(piece, since)| (piece, ((now - since) / APPEAR_SECONDS) as f32)),
            toppled: self.toppled.map(|(color, since)| {
                (color, bounce(((now - since) / TOPPLE_SECONDS).clamp(0.0, 1.0) as f32))
            }),
            simple: stage.is_simple(),
        };
        self.scenery.draw(&mut stage, &shot);
        stage.end();

        hud::labels(ui, &stage, bottom);
        let table = Table { view, info, game, mine, bottom };
        hud::headline(ui, &table);
        let mut portraits = Vec::from(hud::players(ui, &table));
        if let (Some(slots), Some(choosing), Some(color)) = (&slots, self.choosing, mine) {
            portraits.extend(hud::choices(ui, slots, color, choosing.choice));
        }
        // Die Figuren auf den Tafeln liegen über der Oberfläche, daher eine zweite Szene.
        self.scenery.portraits(&mut stage, &portraits);
        drop(stage);

        if let Some(pending) = wish {
            self.pending = Some(pending);
            self.grab = None;
            self.targets.clear();
            group.play(Move::Chess(Action::Move(pending.request)));
        }
        if !ready || mine.is_none() {
            return;
        }
        if over {
            if ui.button(BUTTON, "Nochmal", true) {
                group.rematch();
            }
            return;
        }
        // Wie Esc fragt auch das Aufgeben nach: Es ist schnell aus Versehen gedrückt.
        let asked = self.resign_asked.is_some_and(|since| now - since < CONFIRM_SECONDS);
        let label = if asked { "Wirklich aufgeben?" } else { "Aufgeben" };
        if ui.button(BUTTON, label, true) {
            if asked {
                group.play(Move::Chess(Action::Resign));
            }
            self.resign_asked = (!asked).then_some(now);
        }
    }

    /// Vergleicht den Stand mit dem zuletzt gezeichneten. Ein einzelner neuer Zug
    /// läuft über das Brett; alles andere, etwa eine neue Partie, steht sofort da.
    fn follow(&mut self, ui: &Ui, id: MatchId, game: &Chess, mine: Option<Color>) {
        let state = (id, game.turn());
        if self.shown == Some(state) {
            return;
        }
        let now = get_time();
        let next = self
            .shown
            .is_some_and(|(shown, turn)| shown == id && turn.checked_add(1) == Some(game.turn()));
        let standing = game.standing();
        let resigned =
            matches!(standing, Standing::Won { reason: chess::WinReason::Resignation, .. });
        self.travel = game.last_move().filter(|_| next && !resigned).map(|played| {
            // Hat die Maus die Figur schon aufs Zielfeld getragen, läuft sie nicht noch
            // einmal dorthin; nur eine geschlagene Figur verschwindet noch.
            let carried = self.pending.is_some_and(|pending| {
                pending.dropped
                    && pending.request.from == played.from
                    && pending.request.to == played.to
            });
            let travel =
                Travel { played, color: game.to_move().other(), since: now, landed: false };
            let since = if carried { now - f64::from(travel.seconds()) } else { now };
            Travel { since, ..travel }
        });
        let arrival =
            self.travel.as_ref().map_or(now, |travel| travel.since + f64::from(travel.total()));
        self.toppled = match standing {
            Standing::Won { winner, .. } if next => Some((winner.other(), arrival)),
            // Wer erst jetzt dazukommt, sieht den König schon liegen.
            Standing::Won { winner, .. } => Some((winner.other(), f64::MIN)),
            Standing::Turn(_) | Standing::Draw(_) => None,
        };
        self.announcement = match standing {
            _ if !next => None,
            Standing::Won { winner, .. } => Some(Sound::outcome(Some(winner), mine)),
            Standing::Draw(_) => Some(Sound::Drawn),
            Standing::Turn(_) => game.check().map(|_| Sound::Check),
        };
        if !next {
            self.fresh = None;
            self.cursor = None;
            // Wer „Nochmal“ gedrückt hat, stünde sonst auf „Aufgeben“ an derselben Stelle.
            ui.refocus();
        }
        self.deselect();
        self.choosing = None;
        self.pending = None;
        self.resign_asked = None;
        self.shown = Some(state);
        ui.animate();
    }

    fn select(&mut self, game: &Chess, square: Square) {
        if self.selected != Some(square) {
            self.lift = Spring::default();
        }
        self.selected = Some(square);
        self.targets.clear();
        self.targets.extend(game.legal_moves_from(square));
    }

    /// Ob die gewählte Figur auf dieses Feld ziehen darf.
    fn is_target(&self, square: Square) -> bool {
        self.targets.iter().any(|target| target.to == square)
    }

    fn deselect(&mut self) {
        self.selected = None;
        self.targets.clear();
        self.grab = None;
    }

    /// Der Zug der gewählten Figur auf dieses Feld, wenn er erlaubt ist. Bei einer
    /// Umwandlung öffnet sich zuerst die Auswahl.
    fn request(&mut self, to: Square) -> Option<Pending> {
        let from = self.selected?;
        let target = self.targets.iter().find(|target| target.to == to)?;
        let dropped = self.grab.is_some_and(|grab| grab.dragging);
        if target.is_promotion() {
            self.choosing = Some(Choosing { from, to, choice: None, dropped });
            self.grab = None;
            return None;
        }
        let request = chess::Move { from, to, promotion: None };
        Some(Pending { request, since: get_time(), dropped })
    }

    /// Maus und Tastatur auf dem Brett. Liefert den gewünschten Zug und das Feld
    /// unter dem Zeiger, wenn dort etwas zu tun ist.
    fn interact(
        &mut self,
        ui: &Ui,
        stage: &Stage,
        game: &Chess,
        bottom: Color,
        keyboard: Option<State>,
    ) -> (Option<Pending>, Option<Square>) {
        let movable = |square: Square| game.legal_moves_from(square).next().is_some();
        if let Some(board) = keyboard {
            self.grab = None;
            if !board.focused {
                return (None, None);
            }
            // Die Tastatur beginnt bei der gewählten Figur, sonst vor dem eigenen König.
            let start = self.selected.or_else(|| {
                let king = game.king(bottom)?;
                layout::step(king, (0, 1), bottom)
            });
            // Die Taste, die den Rahmen erst erscheinen lässt, bewegt ihn noch nicht.
            let Some(mut cursor) = self.cursor else {
                self.cursor = start;
                return (None, None);
            };
            let steps = [
                (KeyCode::Left, (-1, 0)),
                (KeyCode::Right, (1, 0)),
                (KeyCode::Up, (0, 1)),
                (KeyCode::Down, (0, -1)),
            ];
            for (key, direction) in steps {
                if is_key_pressed(key) {
                    cursor = layout::step(cursor, direction, bottom).unwrap_or(cursor);
                }
            }
            self.cursor = Some(cursor);
            let at = cursor;
            if !board.activated {
                return (None, None);
            }
            if self.is_target(at) {
                return (self.request(at), None);
            }
            if self.selected != Some(at) && movable(at) {
                self.select(game, at);
            } else {
                self.deselect();
            }
            return (None, None);
        }

        let pointer = ui.pointer();
        let Some(ray) = Ray::through(stage, pointer) else { return (None, None) };
        let carried = self.grab.is_some_and(|grab| grab.dragging);
        let useful = |square: &Square| self.is_target(*square) || (!carried && movable(*square));
        let aimed = if carried {
            // Es zählt das Feld unter dem Fuß der getragenen Figur.
            layout::square_at(ray.on_board, bottom).filter(useful)
        } else {
            // Verdeckt eine Figur, mit der nichts zu tun ist, ein Ziel, gilt das Ziel.
            self.scenery.aimed(ray, game, bottom).into_iter().find(useful)
        };

        if is_mouse_button_pressed(MouseButton::Left) {
            match aimed {
                Some(square) if self.is_target(square) => return (self.request(square), None),
                Some(square) if movable(square) => {
                    let was_selected = self.selected == Some(square);
                    self.select(game, square);
                    self.grab = Some(Grab { origin: pointer, dragging: false, was_selected });
                }
                _ => self.deselect(),
            }
        }
        let Some(grab) = &mut self.grab else { return (None, aimed) };
        if is_mouse_button_down(MouseButton::Left) {
            grab.dragging |= pointer.distance(grab.origin) > DRAG_DISTANCE;
            return (None, aimed);
        }
        // Losgelassen: Die getragene Figur zieht aufs Feld unter ihr oder kehrt zurück.
        let grab = *grab;
        let wish = match aimed.filter(|_| grab.dragging) {
            Some(square) if self.is_target(square) => self.request(square),
            _ => None,
        };
        if wish.is_none() {
            self.grab = None;
            if grab.was_selected && !grab.dragging {
                self.deselect();
            }
        }
        (wish, aimed)
    }

    /// Die Auswahl bei einer Umwandlung. Ein Klick daneben bricht ab.
    fn choose(
        &mut self,
        ui: &Ui,
        game: &Chess,
        slots: &[Rect; CHOICES],
        keyboard: Option<State>,
    ) -> Option<Pending> {
        let choosing = self.choosing.as_mut()?;
        let confirmed = if let Some(board) = keyboard {
            let last = CHOICES - 1;
            let mut choice = choosing.choice.unwrap_or(0);
            if board.focused && is_key_pressed(KeyCode::Up) {
                choice = choice.saturating_sub(1);
            }
            if board.focused && is_key_pressed(KeyCode::Down) {
                choice = (choice + 1).min(last);
            }
            choosing.choice = Some(choice);
            board.activated
        } else {
            choosing.choice = slots.iter().position(|&slot| ui.hovered(slot));
            is_mouse_button_pressed(MouseButton::Left)
        };
        if !confirmed {
            return None;
        }
        let Choosing { from, to, choice, dropped } = *choosing;
        self.choosing = None;
        let promotion = choice.and_then(|choice| Promotion::ALL.get(choice).copied());
        let request = chess::Move { from, to, promotion };
        let allowed = promotion.is_some()
            && game.legal_moves_from(from).any(|legal| legal.action() == Action::Move(request));
        if !allowed {
            self.deselect();
            return None;
        }
        Some(Pending { request, since: get_time(), dropped })
    }

    /// Wo die gewählte Figur steht, wenn nicht über ihrem Feld: unter der Maus, die
    /// sie trägt, oder schon auf dem Zielfeld, bis die Antwort auf den Zug kommt.
    fn held(&self, ui: &Ui, stage: &Stage, game: &Chess, bottom: Color) -> Option<Vec3> {
        let waiting =
            self.pending.filter(|pending| pending.dropped).map(|pending| pending.request.to);
        let chosen = self.choosing.filter(|choosing| choosing.dropped).map(|choosing| choosing.to);
        if let Some(to) = waiting.or(chosen) {
            return Some(layout::center(to, bottom));
        }
        let from = self.selected.filter(|_| self.grab.is_some_and(|grab| grab.dragging))?;
        let grip = self.scenery.grip(game.piece(from)?.kind);
        let ray = Ray::through(stage, ui.pointer())?;
        // Die Figur hängt etwas unter dem Zeiger, als hielte man sie am Hals.
        let reach = layout::HALF + layout::FRAME;
        let hold = ray.at(grip).clamp(Vec3::splat(-reach), Vec3::splat(reach));
        Some(vec3(hold.x, layout::TOP + 0.12, hold.z))
    }

    /// Lässt laufen, was sich bewegt, und löst aus, was dabei geschieht.
    fn animate(&mut self, ui: &Ui, stage: &mut Stage, bottom: Color) {
        let now = get_time();
        if self.pending.is_some_and(|pending| now - pending.since > PENDING_SECONDS) {
            self.pending = None;
            self.deselect();
        }
        let target = f32::from(u8::from(self.selected.is_some()));
        self.lift.update(target, 260.0, 22.0, get_frame_time());
        if !self.lift.rests_at(target) {
            ui.animate();
        }
        let moving = |since: f64, seconds: f64| (since..since + seconds).contains(&now);
        if self.fresh.is_some_and(|(_, since)| moving(since, APPEAR_SECONDS))
            || self.toppled.is_some_and(|(_, since)| now < since + TOPPLE_SECONDS)
            || self.grab.is_some()
        {
            ui.animate();
        }
        let Some(travel) = &mut self.travel else {
            if let Some(sound) = self.announcement.take() {
                ui.speaker().play(sound, 1.0);
            }
            return;
        };
        ui.animate();
        let played = travel.played;
        if travel.has_hit(now)
            && !std::mem::replace(&mut travel.landed, true)
            && let Some((square, kind)) = played.captured
        {
            let piece = Piece { color: travel.color.other(), kind };
            self.fresh = Some((piece, now));
            let place = layout::center(square, bottom) + Vec3::Y * 0.35;
            if !stage.is_simple() {
                stage.burst(&Burst { count: 10, ..Burst::dust(place) });
            }
            let sparks = Burst::sparks(place, spark_tone(piece.color));
            stage.burst(&Burst { count: 12, speed: 3.2, size: 0.15, ..sparks });
            stage.shake(0.16);
            ui.speaker().play(Sound::PieceCaptured, 1.0);
        }
        if travel.is_over(now) {
            if !played.is_capture() {
                ui.speaker().play(Sound::PiecePlaced, 1.0);
            }
            if played.is_promotion() {
                let top = layout::center(played.to, bottom) + Vec3::Y * 1.1;
                let sparks = Burst::sparks(top, palette::mix(WARNING, WHITE, 0.3));
                stage.burst(&Burst { count: 16, speed: 3.4, size: 0.16, ..sparks });
            }
            self.travel = None;
        }
    }
}

/// Farbe der Funken einer geschlagenen Figur.
fn spark_tone(color: Color) -> Tone {
    match color {
        Color::White => IVORY,
        Color::Black => EBONY_TRIM,
    }
}

/// Fällt beschleunigt und federt am Ende einmal kurz zurück.
fn bounce(progress: f32) -> f32 {
    let fall = (progress / 0.7).min(1.0);
    let rest = ((progress - 0.7) / 0.3).clamp(0.0, 1.0);
    fall * fall - 0.07 * (std::f32::consts::PI * rest).sin()
}
