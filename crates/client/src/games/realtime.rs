//! Was die Darstellung der Echtzeitspiele teilt.

use lancenter_net::{GroupView, MatchInfo, MatchKey, Presence, Seat};
use lancenter_realtime::Level;
use macroquad::prelude::*;

use crate::{
    scene::palette::{EMBER, FIELD, GOOD, MUTED, WARNING},
    ui::{Align, Ui, presence_text},
};

/// Mitte des Felds auf der virtuellen Fläche. Rechts daneben stehen die Tafeln.
pub(super) const FIELD_MIDDLE: f32 = 492.0;
/// Spalte der Tafeln, darunter steht der Hinweis auf das Menü.
pub(super) const SIDEBAR: Rect = Rect::new(990.0, 20.0, 270.0, 630.0);
/// Weiter kommt in einem Bild nichts aus eigener Kraft; mehr ist ein Sprung.
pub(super) const LEAP: f32 = 1.5;

/// Ohne neue Daten über diese Zeit wird die Verbindung als gestört angezeigt.
const STALLED_AFTER: f64 = 1.5;
/// Nach einem Ruckler werden höchstens so viele Schritte nachgeholt.
const MAX_STEPS_PER_FRAME: f32 = 6.0;

/// Teilt die Zeit zwischen zwei Bildern in Simulationsschritte und merkt sich, wann
/// zuletzt ein Zustand ankam.
pub(super) struct Pace {
    /// Angefangener Anteil des nächsten Schritts.
    alpha: f32,
    heard: f64,
}

impl Pace {
    pub(super) fn new() -> Self {
        Self { alpha: 0.0, heard: get_time() }
    }

    pub(super) fn alpha(&self) -> f32 {
        self.alpha
    }

    pub(super) fn hear(&mut self) {
        self.heard = get_time();
    }

    pub(super) fn is_stalled(&self) -> bool {
        get_time() - self.heard > STALLED_AFTER
    }

    /// Liefert für jeden fälligen Schritt den Anteil, um den ihm die Darstellung schon
    /// voraus war.
    pub(super) fn steps(&mut self, elapsed: f32, step: f32) -> impl Iterator<Item = f32> + use<> {
        let shown = self.alpha;
        let due = (shown + elapsed / step).min(MAX_STEPS_PER_FRAME);
        self.alpha = due.fract();
        (0..due as u32).map(move |number| if number == 0 { shown } else { 0.0 })
    }
}

/// Was der Starter mit einem Klick an den Bots ändern will.
#[derive(Debug, Clone, Copy)]
pub(super) enum Wish {
    AddBot(Level),
    RemoveBot,
}

pub(super) fn level_name(level: Level) -> &'static str {
    match level {
        Level::Easy => "leicht",
        Level::Medium => "mittel",
        Level::Hard => "schwer",
    }
}

/// Zeilen unter dem Spielstand, mit denen nur der Starter Bots holt oder wegschickt, und nur
/// solange keine Runde läuft.
pub(super) struct BotControls {
    add: bool,
    remove: bool,
}

impl BotControls {
    const LINE: f32 = 26.0;

    pub(super) fn new(view: &GroupView, key: MatchKey, info: &MatchInfo, running: bool) -> Self {
        let open = key.starter == view.me && !running;
        Self {
            add: open && !info.is_crowded(),
            remove: open && info.players.iter().any(|seat| seat.bot().is_some()),
        }
    }

    pub(super) fn height(&self) -> f32 {
        f32::from(u8::from(self.add) + u8::from(self.remove)) * Self::LINE
    }

    /// Zeichnet die Zeilen in die [`SIDEBAR`], von `top` an abwärts.
    pub(super) fn show(&self, ui: &Ui, top: f32) -> Option<Wish> {
        let left = SIDEBAR.x + 14.0;
        let mut line = top + 20.0;
        let mut wish = None;
        if self.add {
            ui.text("Bot hinzufügen:", left, line, 12.0, MUTED, Align::Left);
            // Ein Klick auf die Stufe holt ihn; so braucht die Wahl keinen eigenen Schalter.
            for (level, x) in Level::ALL.into_iter().zip([99.0, 144.0, 192.0]) {
                if ui.link(left + x, line, level_name(level)) {
                    wish = Some(Wish::AddBot(level));
                }
            }
            line += Self::LINE;
        }
        if self.remove && ui.link(left, line, "Bot entfernen") {
            wish = Some(Wish::RemoveBot);
        }
        wish
    }
}

/// Waagerechter Balken, gefüllt bis zum Anteil `share`.
pub(super) fn bar(ui: &Ui, area: Rect, share: f32, color: Color) {
    ui.panel(area, FIELD);
    let width = area.w * share.clamp(0.0, 1.0);
    if width >= 1.0 {
        ui.panel(Rect::new(area.x, area.y, width, area.h), color);
    }
}

/// Farbe für einen Anteil am vollen Zustand.
pub(super) fn health_color(share: f32) -> Color {
    if share > 0.6 {
        GOOD
    } else if share > 0.3 {
        WARNING
    } else {
        EMBER
    }
}

/// Was neben dem Namen eines Mitspielers wichtig ist: ob man es selbst ist oder ob die
/// Verbindung fehlt. Weg und Ping stehen nur in der Gruppe.
pub(super) fn connection(view: &GroupView, key: MatchKey, seat: &Seat) -> Option<(String, Color)> {
    let member = seat.member()?;
    let presence = view.member(member)?.presence;
    let relevant = key.starter == view.me || member == key.starter;
    let shown = match presence {
        Presence::Me => true,
        Presence::Online(_) => false,
        // Zählt nur auf dem Weg zu dem, der das Spiel ausrichtet.
        Presence::Interrupted | Presence::Offline | Presence::OtherVersion(_) => relevant,
    };
    shown.then(|| presence_text(presence))
}

/// Setzt einen Eintrag. Nummern aus dem Netz können außerhalb liegen und bleiben dann ohne
/// Wirkung.
pub(super) fn set<T>(entries: &mut [T], index: usize, value: T) {
    if let Some(entry) = entries.get_mut(index) {
        *entry = value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_split_into_whole_steps() {
        let mut pace = Pace { alpha: 0.5, heard: 0.0 };
        assert_eq!(pace.steps(0.25, 1.0).count(), 0);
        assert_eq!(pace.alpha(), 0.75);
        assert_eq!(pace.steps(1.5, 1.0).collect::<Vec<_>>(), [0.75, 0.0]);
        assert_eq!(pace.alpha(), 0.25);
        assert_eq!(pace.steps(100.0, 1.0).count(), 6, "nach einem Ruckler");
    }
}
