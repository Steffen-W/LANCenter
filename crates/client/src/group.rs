//! Gruppenansicht: Mitglieder, Spielauswahl und das laufende Spiel.

use arboard::Clipboard;
use lancenter_games::Board;
use lancenter_net::{
    EndReason, GameKind, Group, GroupStatus, GroupView, InviteInfo, MatchInfo, MatchKey, Member,
    Presence, Profile, Reachability, SavedGroup, Stage, Transfer, TransferState,
};
use lancenter_update::{StagedUpdate, Version};
use macroquad::prelude::*;

use crate::{
    games::{
        arena::Arena, chess::ChessScreen, connect_four::ConnectFourScreen, derby::Derby,
        ludo::LudoScreen, scrapyard::Scrapyard,
    },
    guide::guide,
    scene::palette::{FIELD, GOOD, MUTED, TEXT, WARNING},
    settings::Settings,
    ui::{Align, Ui, presence_text, shortcut},
    version_label,
};

const NOTICE_SECONDS: f64 = 8.0;
const COPY_SECONDS: f64 = 4.0;
const COPY_DELAY: f64 = 0.1;
/// So lange wartet „Gruppe verlassen“ auf den zweiten Klick.
const CONFIRM_SECONDS: f64 = 3.0;
/// Pause, bevor ein gescheitertes Update ohne Nachfrage erneut beginnt.
const RETRY_SECONDS: f64 = 5.0;

pub(crate) enum Outcome {
    Left,
    Ended(EndReason),
    /// Ein Mitglied hat eine neuere Version geliefert.
    Install(StagedUpdate, Option<SavedGroup>),
}

pub(crate) struct GroupScreen {
    group: Group,
    own: Version,
    /// Zuletzt gespeicherter Stand der Gruppe.
    saved: Option<SavedGroup>,
    /// Eine leere neue Gruppe soll die frühere nicht verdrängen.
    keep_previous: bool,
    /// Ob diese Gruppe auf der Festplatte steht.
    stored: bool,
    arena: Option<Arena>,
    scrapyard: Option<Scrapyard>,
    derby: Option<Derby>,
    connect_four: ConnectFourScreen,
    chess: ChessScreen,
    ludo: LudoScreen,
    watching: Option<MatchKey>,
    /// Spiel, dessen Anleitung offen ist.
    explained: Option<GameKind>,
    transfer: Option<Transfer>,
    /// Wann das letzte Update begonnen hat.
    fetched_at: f64,
    copied: Option<(f64, Result<(), String>)>,
    /// Wann nach Strg+C kopiert wird.
    copy_at: Option<f64>,
    notice: Option<(u32, f64)>,
    leave_asked: Option<f64>,
    /// Wann Esc im laufenden Spiel zuerst gedrückt wurde.
    escape_asked: Option<f64>,
}

impl GroupScreen {
    pub(crate) fn new(group: Group, own: Version, keep_previous: bool) -> Self {
        Self {
            group,
            own,
            saved: None,
            keep_previous,
            stored: !keep_previous,
            arena: None,
            scrapyard: None,
            derby: None,
            connect_four: ConnectFourScreen::default(),
            chess: ChessScreen::default(),
            ludo: LudoScreen::default(),
            watching: None,
            explained: None,
            transfer: None,
            fetched_at: 0.0,
            copied: None,
            copy_at: None,
            notice: None,
            leave_asked: None,
            escape_asked: None,
        }
    }

    pub(crate) fn is_playing(&self) -> bool {
        self.watching.is_some() || self.group.view().playing.is_some()
    }

    /// Ob die gespeicherte Gruppe diese hier ist und nicht eine frühere.
    pub(crate) fn is_saved(&self) -> bool {
        self.stored
    }

    /// Verlässt die Gruppe endgültig.
    pub(crate) fn leave(self) {
        self.group.leave();
    }

    pub(crate) fn frame(
        &mut self,
        ui: &Ui,
        settings: &mut Settings,
        clipboard: &mut Option<Clipboard>,
        profile: &Profile,
    ) -> Option<Outcome> {
        let view = self.group.view();
        match &view.status {
            GroupStatus::Ended(reason) => return Some(Outcome::Ended(reason.clone())),
            GroupStatus::Connecting => {
                ui.scene("Verbindungsaufbau");
                ui.text("Verbindung wird aufgebaut …", 640.0, 360.0, 24.0, TEXT, Align::Center);
                let cancel = ui.button(Rect::new(540.0, 420.0, 200.0, 44.0), "Abbrechen", true)
                    || is_key_pressed(KeyCode::Escape);
                return cancel.then_some(Outcome::Left);
            }
            GroupStatus::Active => self.save(&view, profile),
        }

        let watched = self.watching.filter(|&key| view.match_info(key).is_some());
        self.watching = watched;
        // Entwicklungsstände gehen vor: Wer den neuen hat, spielt ohnehin nicht mehr mit.
        let newer = newest(&view.members, self.own);
        let unasked = newer.is_some_and(|(_, version)| version.updates_unasked(self.own));
        if let Some(key) = view.playing.or(watched).filter(|_| !unasked) {
            ui.scene("Spiel");
            self.play(ui, settings, &view, key);
            return None;
        }
        self.arena = None;
        self.scrapyard = None;
        self.derby = None;
        self.escape_asked = None;
        if let Some(kind) = self.explained {
            if guide(kind).show(ui) {
                self.explained = None;
            }
            return None;
        }
        ui.scene("Gruppe");
        self.lobby(ui, &view, newer, clipboard)
    }

    fn save(&mut self, view: &GroupView, profile: &Profile) {
        if view.saved == self.saved {
            return;
        }
        self.saved.clone_from(&view.saved);
        if let Some(saved) = &self.saved
            && (saved.names().next().is_some() || !self.keep_previous)
        {
            profile.save_group(saved);
            self.stored = true;
        }
    }

    // ----- Laufendes Spiel -----

    fn play(&mut self, ui: &Ui, settings: &mut Settings, view: &GroupView, key: MatchKey) {
        if let Some(info) = view.match_info(key) {
            match &info.stage {
                Stage::Arena => {
                    if self.arena.as_ref().is_none_or(|arena| arena.id() != key.id) {
                        self.arena = Some(Arena::new(key.id));
                    }
                    if let Some(arena) = &mut self.arena {
                        arena.frame(ui, &mut self.group, view, (key, info));
                    }
                }
                Stage::Scrapyard => {
                    if self.scrapyard.as_ref().is_none_or(|yard| yard.id() != key.id) {
                        self.scrapyard = Some(Scrapyard::new(key.id));
                    }
                    if let Some(yard) = &mut self.scrapyard {
                        yard.frame(ui, &mut self.group, view, (key, info));
                    }
                }
                Stage::Derby | Stage::Race => {
                    if self.derby.as_ref().is_none_or(|derby| derby.id() != key.id) {
                        self.derby = Some(Derby::new(key.id));
                    }
                    if let Some(derby) = &mut self.derby {
                        let chase = &mut settings.chase_camera;
                        derby.frame(ui, &mut self.group, view, (key, info), chase);
                    }
                }
                Stage::Board(board) => match board {
                    Board::ConnectFour(game) => {
                        let state = (game, game.status());
                        self.connect_four.frame(ui, &self.group, view, info, state);
                    }
                    Board::Chess(game) => self.chess.frame(ui, &self.group, view, info, game),
                    Board::Ludo(game) => {
                        self.ludo.frame(ui, &self.group, view, info, game.as_ref());
                    }
                },
            }
        } else {
            ui.text("Beitritt …", 640.0, 360.0, 24.0, TEXT, Align::Center);
        }
        // Esc ist schnell aus Versehen gedrückt und fragt deshalb während des Spiels nach.
        let recent = |since| get_time() - since < CONFIRM_SECONDS;
        let asked = self.escape_asked.is_some_and(recent);
        let running = view.playing.is_some()
            && view.match_info(key).is_some_and(|info| match &info.stage {
                Stage::Arena | Stage::Scrapyard | Stage::Derby | Stage::Race => true,
                Stage::Board(board) => info.is_full() && !board.is_over(),
            });
        let mut back = false;
        if is_key_pressed(KeyCode::Escape) {
            back = asked || !running;
            self.escape_asked = Some(get_time());
        }
        let label = if asked { "Nochmal Esc: verlassen" } else { "Zurück zur Gruppe (Esc)" };
        if ui.button(Rect::new(990.0, 654.0, 270.0, 40.0), label, true) || back {
            self.watching = None;
            self.group.leave_match();
        }
    }

    // ----- Gruppe -----

    fn lobby(
        &mut self,
        ui: &Ui,
        view: &GroupView,
        newer: Option<(&Member, Version)>,
        clipboard: &mut Option<Clipboard>,
    ) -> Option<Outcome> {
        ui.text("Deine Gruppe", 40.0, 66.0, 34.0, TEXT, Align::Left);
        if let Some(info) = &view.invite {
            self.invite(ui, info, clipboard);
        }
        self.members(ui, view);

        ui.card(Rect::new(470.0, 130.0, 770.0, 510.0));
        let (top, outcome) = self.update(ui, view, newer);
        if outcome.is_some() {
            return outcome;
        }
        self.games(ui, view, top);

        self.notice(ui, view);
        let version = format!("Version {}", version_label());
        ui.text(&version, 1240.0, 700.0, 14.0, MUTED, Align::Right);
        let asked = self.leave_asked.is_some_and(|since| get_time() - since < CONFIRM_SECONDS);
        let label = if asked { "Wirklich verlassen?" } else { "Gruppe verlassen" };
        if ui.button(Rect::new(40.0, 660.0, 230.0, 42.0), label, true) {
            if asked {
                return Some(Outcome::Left);
            }
            self.leave_asked = Some(get_time());
        }
        None
    }

    fn members(&self, ui: &Ui, view: &GroupView) {
        const ROW: f32 = 40.0;
        ui.card(Rect::new(40.0, 130.0, 400.0, 510.0));
        ui.text("Mitglieder", 60.0, 164.0, 17.0, MUTED, Align::Left);
        for (row, member) in view.members.iter().take(11).enumerate() {
            let y = 200.0 + row as f32 * ROW;
            let (status, status_color) = presence_text(member.presence);
            let online = matches!(member.presence, Presence::Me | Presence::Online(_));
            ui.dot(vec2(68.0, y - 6.0), if online { GOOD } else { status_color });
            let color = if online { TEXT } else { MUTED };
            ui.text(member.name.as_str(), 86.0, y, 18.0, color, Align::Left);
            let offline = member.presence == Presence::Offline;
            let right = if offline { 390.0 } else { 422.0 };
            ui.text(&status, right, y, 14.0, status_color, Align::Right);
            // Wer nicht mehr kommt, lässt sich aus der Liste nehmen.
            if offline && ui.small_button(Rect::new(400.0, y - 18.0, 24.0, 24.0), "×") {
                self.group.forget(member.id);
            }
        }
        if view.members.len() == 1 {
            let line = |text, y| ui.text(text, 60.0, y, 15.0, MUTED, Align::Left);
            line("Noch niemand hier. Kopiere die Einladung", 250.0);
            line("und schicke sie deinen Freunden.", 272.0);
        }
    }

    fn games(&mut self, ui: &Ui, view: &GroupView, top: f32) {
        /// Unterkante der Tafel und Höhe eines laufenden Spiels. Auch unter einem Hinweis auf
        /// ein Update bleibt Platz für zwei.
        const BOTTOM: f32 = 622.0;
        const MATCH: f32 = 46.0;
        /// Die Spiele stehen in Spalten nebeneinander.
        const COLUMNS: usize = 2;
        const CELL: Vec2 = Vec2::new(360.0, 52.0);
        const GAP: f32 = 6.0;
        ui.text("Spiel starten", 490.0, top + 34.0, 17.0, MUTED, Align::Left);
        for (index, kind) in GameKind::ALL.into_iter().enumerate() {
            let x = 490.0 + (index % COLUMNS) as f32 * (CELL.x + GAP);
            let y = top + 48.0 + (index / COLUMNS) as f32 * (CELL.y + GAP);
            let guide = guide(kind);
            ui.panel(Rect::new(x, y, CELL.x, CELL.y), FIELD);
            ui.text(guide.name, x + 14.0, y + 22.0, 18.0, TEXT, Align::Left);
            ui.text(guide.summary, x + 14.0, y + 43.0, 12.0, MUTED, Align::Left);
            if ui.link(x + 172.0, y + 22.0, "Anleitung") {
                self.explained = Some(kind);
            }
            if ui.button(Rect::new(x + 252.0, y + 4.0, 100.0, 26.0), "Starten", true) {
                self.group.start_match(kind);
            }
        }

        let rows = GameKind::ALL.len().div_ceil(COLUMNS) as f32;
        let top = top + 48.0 + rows * (CELL.y + GAP);
        ui.text("Laufende Spiele", 490.0, top + 28.0, 17.0, MUTED, Align::Left);
        if view.matches.is_empty() {
            ui.text("Gerade spielt niemand", 490.0, top + 62.0, 16.0, MUTED, Align::Left);
        }
        let visible = ((BOTTOM - top - 40.0) / MATCH).round() as usize;
        for (row, (key, info)) in view.matches.iter().take(visible).enumerate() {
            let y = top + 40.0 + row as f32 * MATCH;
            let title = format!("{}: {}", guide(info.kind()).name, player_names(info));
            let title = ui.shortened(&title, 550.0, 17.0);
            ui.text(&title, 490.0, y + 26.0, 17.0, TEXT, Align::Left);
            let connected = view
                .member(key.starter)
                .is_some_and(|member| matches!(member.presence, Presence::Online(_)));
            let button = Rect::new(1060.0, y, 144.0, 38.0);
            if !info.is_full() {
                if ui.button(button, "Mitspielen", connected) {
                    self.group.join_match(*key);
                }
            } else if matches!(info.stage, Stage::Board(_)) {
                if ui.button(button, "Zusehen", connected) {
                    self.watching = Some(*key);
                }
            } else {
                ui.text("voll", 1190.0, y + 25.0, 15.0, MUTED, Align::Right);
            }
        }
        if view.matches.len() > visible {
            let more = format!("und {} weitere", view.matches.len() - visible);
            ui.text(&more, 1204.0, top + 28.0, 15.0, MUTED, Align::Right);
        }
    }

    /// Hinweis auf eine neuere Version. Liefert die Höhe, ab der noch Platz ist.
    /// `newer` ist das Ergebnis von [`newest`].
    fn update(
        &mut self,
        ui: &Ui,
        view: &GroupView,
        newer: Option<(&Member, Version)>,
    ) -> (f32, Option<Outcome>) {
        const TOP: f32 = 130.0;
        let state = self.transfer.as_ref().map(Transfer::state);
        if state.is_none() && newer.is_none() {
            return (TOP, None);
        }
        let area = Rect::new(490.0, TOP + 16.0, 730.0, 78.0);
        ui.panel(area, FIELD);
        ui.outline(area, WARNING);
        let below = area.y + area.h - 4.0;
        let line =
            |text: &str, y, color| ui.text(text, 510.0, area.y + y, 16.0, color, Align::Left);
        let button = Rect::new(1024.0, area.y + 18.0, 180.0, 42.0);
        // Zwischen Entwicklungsständen ohne Nachfrage, nach einem Fehler mit etwas Abstand.
        let idle = match state {
            None => true,
            Some(TransferState::Failed(_)) => get_time() - self.fetched_at > RETRY_SECONDS,
            Some(_) => false,
        };
        let mut fetch = newer.is_some_and(|(_, version)| idle && version.updates_unasked(self.own));
        match state {
            None => {
                if let Some((member, version)) = newer {
                    line(&format!("{} hat Version {version}", member.name), 32.0, TEXT);
                    line("Vom Entwickler signiert, startet danach neu", 58.0, MUTED);
                    fetch |= ui.button(button, "Aktualisieren", true);
                }
            }
            Some(TransferState::Connecting) => line("Update wird vorbereitet …", 45.0, TEXT),
            Some(TransferState::Transferring { done, total }) => {
                line("Update wird geladen …", 45.0, TEXT);
                ui.progress(Rect::new(760.0, area.y + 18.0, 440.0, 22.0), done, total);
            }
            Some(TransferState::Received) => {
                let update = self.transfer.take().and_then(|transfer| transfer.take_update());
                let group = view.saved.clone();
                return (below, update.map(|update| Outcome::Install(update, group)));
            }
            Some(TransferState::Failed(error)) => {
                line("Update fehlgeschlagen", 32.0, WARNING);
                line(&error.to_string(), 58.0, MUTED);
                fetch |= ui.button(button, "Nochmal", newer.is_some());
            }
        }
        if let Some((member, _)) = newer.filter(|_| fetch) {
            self.fetched_at = get_time();
            self.transfer = Some(self.group.fetch_update(member.id));
        }
        (below, None)
    }

    fn notice(&mut self, ui: &Ui, view: &GroupView) {
        let Some(notice) = &view.notice else { return };
        let (_, since) = *match &mut self.notice {
            Some(shown) if shown.0 == notice.number => shown,
            shown => shown.insert((notice.number, get_time())),
        };
        if get_time() - since < NOTICE_SECONDS {
            ui.text(&notice.text, 760.0, 688.0, 18.0, WARNING, Align::Center);
        }
    }

    fn invite(&mut self, ui: &Ui, info: &InviteInfo, clipboard: &mut Option<Clipboard>) {
        let ready = info.reachability != Reachability::Checking;
        // macroquad leert bei Strg+C selbst die Zwischenablage, daher erst danach.
        if ready && shortcut(KeyCode::C) {
            self.copy_at = Some(get_time() + COPY_DELAY);
        }
        let due = self.copy_at.is_some_and(|at| get_time() >= at);
        if ui.button(Rect::new(930.0, 24.0, 310.0, 50.0), "Einladung kopieren", ready) || due {
            self.copy_at = None;
            self.copied = Some((get_time(), copy(clipboard, info.invite.to_string())));
        }
        let (status, status_color) = match info.reachability {
            Reachability::Checking => ("Erreichbarkeit wird geprüft …".into(), MUTED),
            Reachability::Internet => ("Beitritt über LAN und Internet möglich".into(), GOOD),
            Reachability::PublicAddress => {
                (format!("Internet nur, wenn der Router UDP {} zulässt", info.port), WARNING)
            }
            Reachability::LanOnly => ("Nur im lokalen Netzwerk erreichbar".into(), WARNING),
        };
        ui.text(&status, 910.0, 46.0, 14.0, status_color, Align::Right);
        let copied = self.copied.as_ref().filter(|(since, _)| get_time() - since < COPY_SECONDS);
        let (hint, hint_color) = match copied {
            None => ("Gilt, solange es die Gruppe gibt: nur privat teilen", MUTED),
            Some((_, Ok(()))) => ("Kopiert! Jetzt z. B. in Discord einfügen", GOOD),
            Some((_, Err(message))) => (message.as_str(), WARNING),
        };
        ui.text(hint, 910.0, 68.0, 14.0, hint_color, Align::Right);
    }
}

fn player_names(info: &MatchInfo) -> String {
    /// Mehr Namen passen nicht in eine Zeile.
    const VISIBLE: usize = 2;
    let names: Vec<_> = info.players.iter().take(VISIBLE).map(|seat| seat.name.as_str()).collect();
    match info.stage {
        _ if info.players.len() > VISIBLE => {
            format!("{} und {} weitere", names.join(", "), info.players.len() - VISIBLE)
        }
        Stage::Board(_) => names.join(" gegen "),
        Stage::Arena | Stage::Scrapyard | Stage::Derby | Stage::Race => names.join(", "),
    }
}

/// Mitglied mit der neuesten Version, die die eigene ersetzen darf.
fn newest(members: &[Member], own: Version) -> Option<(&Member, Version)> {
    members
        .iter()
        .filter_map(|member| match member.presence {
            Presence::OtherVersion(version) if version.updates(own) => Some((member, version)),
            _ => None,
        })
        .max_by_key(|&(_, version)| version)
}

fn copy(clipboard: &mut Option<Clipboard>, code: String) -> Result<(), String> {
    clipboard
        .as_mut()
        .ok_or("Die Zwischenablage ist nicht verfügbar")?
        .set_text(code)
        .map_err(|error| format!("Kopieren fehlgeschlagen: {error}"))
}
