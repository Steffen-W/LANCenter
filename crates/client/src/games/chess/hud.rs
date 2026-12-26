//! Texte und Tafeln über dem Brett: wer am Zug ist, die Spieler, die Beschriftung
//! der Felder und die Auswahl bei einer Umwandlung.

use lancenter_games::chess::{
    Chess, Color, DrawReason, Piece, PieceKind, Promotion, SIZE, Square, Standing, WinReason,
};
use lancenter_net::{GroupView, MatchInfo, Presence, Seat};
use macroquad::{color::Color as Tone, prelude::*};

use super::{
    layout::{self, FRAME, HALF},
    render::Portrait,
};
use crate::{
    scene::{
        Stage,
        palette::{self, ACCENT_HOVER, FIELD, GOOD, MUTED, TEXT, WARNING},
    },
    ui::{Align, Ui},
};

/// Kantenlänge eines Felds der Auswahl bei einer Umwandlung, und die Höhe des Felds
/// zum Abbrechen darunter.
const SLOT: f32 = 62.0;
const CANCEL: f32 = 30.0;
/// Felder der Auswahl: vier Figuren und Abbrechen.
pub(super) const CHOICES: usize = Promotion::ALL.len() + 1;

/// Wer spielt und wie es steht.
pub(super) struct Table<'a> {
    pub view: &'a GroupView,
    pub info: &'a MatchInfo,
    pub game: &'a Chess,
    /// Die eigene Farbe; `None` für Zuschauer.
    pub mine: Option<Color>,
    /// Farbe, die unten sitzt.
    pub bottom: Color,
}

impl Table<'_> {
    fn seat(&self, color: Color) -> Option<&Seat> {
        self.info.player(self.game.side(color))
    }

    fn name(&self, color: Color) -> &str {
        self.seat(color).map_or("?", |seat| seat.name.as_str())
    }

    /// Ob die Verbindung zu diesem Spieler gerade fehlt.
    fn is_away(&self, color: Color) -> bool {
        let member =
            self.seat(color).and_then(Seat::member).and_then(|member| self.view.member(member));
        member.is_some_and(|member| !matches!(member.presence, Presence::Me | Presence::Online(_)))
    }
}

pub(super) fn headline(ui: &Ui, table: &Table) {
    let mine = table.mine;
    let won = |winner: Color| {
        if Some(winner) == mine {
            ("Du hast gewonnen!".to_owned(), GOOD)
        } else {
            (format!("{} hat gewonnen", table.name(winner)), TEXT)
        }
    };
    let absent = [Color::White, Color::Black].into_iter().find(|&color| table.is_away(color));
    let (text, color) = match table.game.standing() {
        _ if !table.info.is_full() => ("Warte auf jemanden, der mitspielt …".into(), MUTED),
        Standing::Won { winner, reason } => {
            let reason = match reason {
                WinReason::Checkmate => "Matt",
                WinReason::Resignation => "Aufgabe",
            };
            let (result, color) = won(winner);
            (format!("{reason}: {result}"), color)
        }
        Standing::Draw(reason) => {
            let reason = match reason {
                DrawReason::Stalemate => "Patt",
                DrawReason::InsufficientMaterial => "zu wenig Material",
                DrawReason::FiftyMoves => "50-Züge-Regel",
                DrawReason::Repetition => "Stellungswiederholung",
            };
            (format!("Remis: {reason}"), TEXT)
        }
        Standing::Turn(_) if absent.is_some() => {
            let name = absent.map_or("?", |color| table.name(color));
            (format!("Verbindung zu {name} unterbrochen, einen Moment …"), WARNING)
        }
        Standing::Turn(turn) => {
            let check = if table.game.check().is_some() { "Schach! " } else { "" };
            if Some(turn) == mine {
                let color = if check.is_empty() { GOOD } else { WARNING };
                (format!("{check}Du bist am Zug"), color)
            } else {
                (format!("{check}{} ist am Zug", table.name(turn)), TEXT)
            }
        }
    };
    ui.text(&text, 640.0, 56.0, 28.0, color, Align::Center);
}

/// Tafel eines Spielers: wer unten sitzt, links unten, wer oben sitzt, rechts oben.
/// Schräg gegenüber bleibt neben dem Brett Platz für die Figuren, die er geschlagen hat.
fn card(color: Color, bottom: Color) -> Rect {
    if color == bottom {
        Rect::new(36.0, 506.0, 196.0, 138.0)
    } else {
        Rect::new(1048.0, 96.0, 196.0, 138.0)
    }
}

/// Die Tafeln beider Spieler. Liefert die Könige dazu, die die Bühne darüber zeichnet.
pub(super) fn players(ui: &Ui, table: &Table) -> [Portrait; 2] {
    let running = table.info.is_full() && !table.game.is_over();
    [Color::White, Color::Black].map(|color| {
        let area = card(color, table.bottom);
        ui.card(area);
        if running && table.game.to_move() == color {
            ui.outline(area, if Some(color) == table.mine { GOOD } else { TEXT });
        }
        let middle = area.center().x;
        let seat = table.seat(color);
        let name = seat.map_or("noch frei", |seat| seat.name.as_str());
        let tone = if seat.is_some() { TEXT } else { MUTED };
        ui.text(name, middle, area.y + 104.0, 17.0, tone, Align::Center);
        let role = match color {
            Color::White => "Weiß",
            Color::Black => "Schwarz",
        };
        let own = seat.is_some_and(|seat| seat.member() == Some(table.view.me));
        let role = if own { format!("{role} · du") } else { role.to_owned() };
        ui.text(&role, middle, area.y + 125.0, 14.0, MUTED, Align::Center);
        // Ein helleres Feld hinter dem König, damit auch der dunkle sich abhebt.
        ui.panel(Rect::new(middle - 34.0, area.y + 10.0, 68.0, 74.0), FIELD);
        Portrait {
            piece: Piece { color, kind: PieceKind::King },
            at: vec2(middle, area.y + 47.0),
            size: 50.0,
        }
    })
}

/// Buchstaben und Zahlen auf dem Rahmen, vorn und links.
pub(super) fn labels(ui: &Ui, stage: &Stage, bottom: Color) {
    const SIZE_POINTS: f32 = 13.0;
    let color = palette::with_alpha(TEXT, 0.62);
    let margin = HALF + FRAME / 2.0;
    let label = |text: char, place: Vec3| {
        let Some(at) = stage.project(place) else { return };
        let mut buffer = [0; 4];
        let text = text.encode_utf8(&mut buffer);
        ui.text(text, at.x, at.y + SIZE_POINTS * 0.36, SIZE_POINTS, color, Align::Center);
    };
    for index in 0..SIZE {
        let Some(square) = Square::new(index, index) else { continue };
        let place = layout::center(square, bottom);
        label(char::from(b'a' + index), vec3(place.x, place.y, margin));
        label(char::from(b'1' + index), vec3(-margin, place.y, place.z));
    }
}

/// Wo die Felder der Auswahl bei einer Umwandlung liegen: eine Spalte vom Zielfeld
/// zum Spieler hin, zuletzt das Feld zum Abbrechen.
pub(super) fn choice_slots(stage: &Stage, to: Square, bottom: Color) -> [Rect; CHOICES] {
    let far_edge = layout::center(to, bottom) - Vec3::Z * 0.5;
    let anchor = stage.project(far_edge).unwrap_or_default();
    let left = anchor.x - SLOT / 2.0;
    let mut top = anchor.y - 4.0;
    std::array::from_fn(|index| {
        let height = if index < Promotion::ALL.len() { SLOT } else { CANCEL };
        let slot = Rect::new(left, top, SLOT, height);
        top += height;
        slot
    })
}

/// Zeichnet die Auswahl bei einer Umwandlung. Liefert die Figuren, die die Bühne
/// darüber zeichnet.
pub(super) fn choices(
    ui: &Ui,
    slots: &[Rect; CHOICES],
    color: Color,
    chosen: Option<usize>,
) -> Vec<Portrait> {
    const PADDING: f32 = 6.0;
    let (Some(first), Some(last)) = (slots.first(), slots.last()) else { return Vec::new() };
    let frame = Rect::new(
        first.x - PADDING,
        first.y - PADDING,
        first.w + 2.0 * PADDING,
        last.bottom() - first.y + 2.0 * PADDING,
    );
    ui.card(frame);
    let highlight = |slot: Rect, tone: Tone| {
        ui.panel(Rect::new(slot.x + 2.0, slot.y + 2.0, slot.w - 4.0, slot.h - 4.0), tone);
    };
    let mut portraits = Vec::with_capacity(Promotion::ALL.len());
    for (index, slot) in slots.iter().enumerate() {
        let active = chosen == Some(index);
        let Some(promotion) = Promotion::ALL.get(index) else {
            if active {
                highlight(*slot, FIELD);
            }
            let tone = if active { TEXT } else { MUTED };
            ui.text("×", slot.center().x, slot.center().y + 7.0, 20.0, tone, Align::Center);
            continue;
        };
        highlight(*slot, if active { ACCENT_HOVER } else { FIELD });
        portraits.push(Portrait {
            piece: Piece { color, kind: promotion.kind() },
            at: slot.center(),
            size: 42.0,
        });
    }
    if ui.by_keyboard() {
        let hint = "↑ ↓ wählen, Eingabe bestätigt";
        ui.text(hint, frame.center().x, frame.bottom() + 20.0, 13.0, MUTED, Align::Center);
    }
    portraits
}
