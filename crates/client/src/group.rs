//! Gruppenansicht: Mitglieder, Spielauswahl und das laufende Spiel.

use arboard::Clipboard;
use lancenter_games::Board;
use lancenter_net::{
    EndReason, GameKind, Group, GroupStatus, GroupView, InviteInfo, MAX_GROUP_NAME_CHARS,
    MAX_PASSWORD_CHARS, MatchInfo, MatchKey, Member, Presence, Profile, Reachability, SavedGroup,
    Stage, Transfer, TransferState,
};
use lancenter_update::{StagedUpdate, Version};
use macroquad::prelude::*;

use crate::{
    files::Files,
    games::{
        arena::Arena,
        chess::ChessScreen,
        connect_four::ConnectFourScreen,
        derby::Derby,
        ludo::LudoScreen,
        pause::{Choice, Offer, Pause},
        scrapyard::Scrapyard,
    },
    guide::guide,
    scene::palette::{FIELD, GOOD, MUTED, TEXT, WARNING},
    settings::Settings,
    ui::{Align, CONFIRM_SECONDS, SURFACE, Ui, presence_text, shortcut},
    version_label,
};

const NOTICE_SECONDS: f64 = 8.0;
/// So lange nach einer Übertragung wartet ein Update, falls es gleich weitergeht.
const TRANSFER_GRACE: f64 = 10.0;
const COPY_SECONDS: f64 = 4.0;
const COPY_DELAY: f64 = 0.1;
/// Pause, bevor ein gescheitertes Update ohne Nachfrage erneut beginnt.
const RETRY_SECONDS: f64 = 5.0;

pub(crate) enum Outcome {
    /// Zurück zur Startseite. Man ist dann offline, gehört aber weiter dazu.
    Home,
    /// Der Beitritt wurde abgebrochen.
    Cancelled,
    Ended(EndReason),
    /// Ein Mitglied hat eine neuere Version geliefert.
    Install(StagedUpdate, Option<SavedGroup>),
}

pub(crate) struct GroupScreen {
    group: Group,
    own: Version,
    /// Zuletzt gespeicherter Stand der Gruppe.
    saved: Option<SavedGroup>,
    arena: Option<Arena>,
    scrapyard: Option<Scrapyard>,
    derby: Option<Derby>,
    connect_four: ConnectFourScreen,
    chess: ChessScreen,
    ludo: LudoScreen,
    pause: Pause,
    watching: Option<MatchKey>,
    /// Spiel, dessen Anleitung offen ist.
    explained: Option<GameKind>,
    files: Files,
    /// Ob die Ansicht mit den Dateien offen ist.
    sharing: bool,
    /// Wann zuletzt Dateien abgelegt wurden.
    dropped_at: Option<f64>,
    /// Wann zuletzt Dateien übertragen wurden.
    transferred_at: Option<f64>,
    transfer: Option<Transfer>,
    /// Wann das letzte Update begonnen hat.
    fetched_at: f64,
    copied: Option<(f64, Result<(), String>)>,
    /// Wann nach Strg+C kopiert wird.
    copy_at: Option<f64>,
    notice: Option<(u32, f64)>,
    /// Neuer Name der Gruppe, solange er eingegeben wird.
    renaming: Option<String>,
    /// Dasselbe für das Passwort.
    locking: Option<String>,
    /// Wann nachgefragt wurde, weil der Weg zur Startseite etwas abbricht.
    home_asked: Option<f64>,
}

impl GroupScreen {
    pub(crate) fn new(group: Group, own: Version) -> Self {
        Self {
            group,
            own,
            saved: None,
            arena: None,
            scrapyard: None,
            derby: None,
            connect_four: ConnectFourScreen::default(),
            chess: ChessScreen::default(),
            ludo: LudoScreen::default(),
            pause: Pause::default(),
            watching: None,
            explained: None,
            files: Files::new(),
            sharing: false,
            dropped_at: None,
            transferred_at: None,
            transfer: None,
            fetched_at: 0.0,
            copied: None,
            copy_at: None,
            notice: None,
            renaming: None,
            locking: None,
            home_asked: None,
        }
    }

    pub(crate) fn is_playing(&self) -> bool {
        self.watching.is_some() || self.group.view().playing.is_some()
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
        profile: &mut Profile,
    ) -> Option<Outcome> {
        let view = self.group.view();
        match &view.status {
            GroupStatus::Ended(reason) => return Some(Outcome::Ended(reason.clone())),
            GroupStatus::Connecting => {
                ui.scene("Verbindungsaufbau");
                ui.text("Verbindung wird aufgebaut …", 640.0, 360.0, 24.0, TEXT, Align::Center);
                let cancel = ui.button(Rect::new(540.0, 420.0, 200.0, 44.0), "Abbrechen", true)
                    || ui.key_pressed(KeyCode::Escape);
                return cancel.then_some(Outcome::Cancelled);
            }
            GroupStatus::Active => self.save(&view, profile),
        }

        let watched = self.watching.filter(|&key| view.match_info(key).is_some());
        self.watching = watched;
        // Entwicklungsstände gehen vor: Wer den neuen hat, spielt ohnehin nicht mehr mit.
        let newer = newest(&view.members, self.own);
        // Der Neustart würde aber jeden Download und jede Weitergabe abbrechen.
        // Zwischen zwei Verbindungen ist kurz keiner dabei, daher die Frist.
        if self.files.is_loading() || view.is_uploading() {
            self.transferred_at = Some(get_time());
        }
        let transferring =
            self.transferred_at.is_some_and(|since| get_time() - since < TRANSFER_GRACE);
        let unasked =
            !transferring && newer.is_some_and(|(_, version)| version.updates_unasked(self.own));
        let played = view.playing.or(watched).filter(|_| !unasked);
        self.files.resume(&self.group, &view);
        self.collect_dropped(played.is_some(), clipboard);
        if let Some(key) = played {
            self.play(ui, settings, &view, key);
            // Über dem Spiel stört nur, was man gerade selbst ausgelöst hat.
            if self.dropped_at.is_some_and(|since| get_time() - since < NOTICE_SECONDS)
                && let Some(notice) = self.notice(&view)
            {
                ui.outlined_text(notice, vec2(SURFACE.x / 2.0, 700.0), 16.0, WARNING);
            }
            return None;
        }
        self.arena = None;
        self.scrapyard = None;
        self.derby = None;
        self.pause = Pause::default();
        if let Some(kind) = self.explained {
            if guide(kind).show(ui) {
                self.explained = None;
            }
            return None;
        }
        // Ein Update ohne Nachfrage zeigt seinen Fortschritt in der Gruppe.
        if self.sharing && !unasked {
            let notice = self.notice(&view);
            self.sharing = !self.files.show(ui, &self.group, &view, notice);
            return None;
        }
        ui.scene("Gruppe");
        self.lobby(ui, &view, newer, transferring, clipboard)
    }

    /// Bietet an, was ins Fenster gezogen oder mit Strg+V eingefügt wurde.
    fn collect_dropped(&mut self, playing: bool, clipboard: &mut Option<Clipboard>) {
        let mut paths: Vec<_> =
            get_dropped_files().into_iter().filter_map(|file| file.path).collect();
        if !playing
            && shortcut(KeyCode::V)
            && let Some(copied) = clipboard.as_mut().and_then(|c| c.get().file_list().ok())
        {
            paths.extend(copied);
        }
        if paths.is_empty() {
            return;
        }
        tracing::info!(count = paths.len(), "Dateien abgelegt");
        self.group.offer(paths);
        self.dropped_at = Some(get_time());
        if !playing {
            self.explained = None;
            self.sharing = true;
        }
    }

    fn save(&mut self, view: &GroupView, profile: &mut Profile) {
        if view.saved == self.saved {
            return;
        }
        self.saved.clone_from(&view.saved);
        if let Some(saved) = &self.saved {
            profile.save_group(saved);
        }
    }

    // ----- Laufendes Spiel -----

    fn play(&mut self, ui: &Ui, settings: &mut Settings, view: &GroupView, key: MatchKey) {
        self.pause.begin(ui);
        let mut offer = Offer::default();
        if let Some(info) = view.match_info(key) {
            let running = match &info.stage {
                Stage::Arena => {
                    if self.arena.as_ref().is_none_or(|arena| arena.id() != key.id) {
                        self.arena = Some(Arena::new(key.id));
                    }
                    self.arena.as_mut().is_some_and(|arena| {
                        arena.frame(ui, &mut self.group, view, (key, info));
                        arena.in_round()
                    })
                }
                Stage::Scrapyard => {
                    if self.scrapyard.as_ref().is_none_or(|yard| yard.id() != key.id) {
                        self.scrapyard = Some(Scrapyard::new(key.id));
                    }
                    if let Some(yard) = &mut self.scrapyard {
                        yard.frame(ui, &mut self.group, view, (key, info));
                    }
                    true
                }
                Stage::Derby | Stage::Race => {
                    if self.derby.as_ref().is_none_or(|derby| derby.id() != key.id) {
                        self.derby = Some(Derby::new(key.id));
                    }
                    self.derby.as_mut().is_some_and(|derby| {
                        let chase = &mut settings.chase_camera;
                        derby.frame(ui, &mut self.group, view, (key, info), chase);
                        derby.in_round()
                    })
                }
                Stage::Board(board) => {
                    match board {
                        Board::ConnectFour(game) => {
                            let state = (game, game.status());
                            self.connect_four.frame(ui, &self.group, view, info, state);
                        }
                        Board::Chess(game) => self.chess.frame(ui, &self.group, view, info, game),
                        Board::Ludo(game) => {
                            self.ludo.frame(ui, &self.group, view, info, game.as_ref());
                        }
                    }
                    info.is_full() && !board.is_over()
                }
            };
            let me = info.seat(view.me).map(|seat| seat.id);
            offer = Offer::new(info.kind(), &info.stage, me, key.starter == view.me, running);
        } else {
            ui.text("Beitritt …", 640.0, 360.0, 24.0, TEXT, Align::Center);
        }
        match self.pause.show(ui, settings, &offer) {
            Some(Choice::AbortRound) => self.group.abort_round(),
            Some(Choice::Resign(action)) => self.group.play(action),
            Some(Choice::Leave) => {
                self.watching = None;
                self.group.leave_match();
            }
            None => {}
        }
    }

    // ----- Gruppe -----

    fn lobby(
        &mut self,
        ui: &Ui,
        view: &GroupView,
        newer: Option<(&Member, Version)>,
        transferring: bool,
        clipboard: &mut Option<Clipboard>,
    ) -> Option<Outcome> {
        self.title(ui, view);
        if let Some(info) = &view.invite {
            self.invite(ui, info, clipboard);
        }
        self.members(ui, view);
        self.password(ui, view);

        ui.card(Rect::new(470.0, 130.0, 770.0, 510.0));
        let (top, outcome) = self.update(ui, view, newer, transferring);
        if outcome.is_some() {
            return outcome;
        }
        self.games(ui, view, top);

        if let Some(notice) = self.notice(view) {
            ui.text(notice, 760.0, 660.0, 16.0, WARNING, Align::Center);
        }
        let version = format!("Version {}", version_label());
        ui.text(&version, 1240.0, 700.0, 14.0, MUTED, Align::Right);
        // Man bleibt Mitglied. Nachzufragen lohnt nur, wenn dabei etwas abbricht.
        let offering = view.offers.iter().any(|info| info.owner == view.me);
        // Ohne andere Mitglieder wird die Gruppe nicht gemerkt, und ihre Einladung verfällt.
        let invited = view.members.len() == 1 && self.copied.is_some();
        let asked = self.home_asked.is_some_and(|since| get_time() - since < CONFIRM_SECONDS);
        let label = match asked {
            true if transferring => "Laden abbrechen?",
            true if offering => "Angebote beenden?",
            true if invited => "Code verwerfen?",
            _ => "Zur Startseite",
        };
        if ui.button(Rect::new(40.0, 660.0, 230.0, 42.0), label, true) {
            if asked || !(transferring || offering || invited) {
                return Some(Outcome::Home);
            }
            self.home_asked = Some(get_time());
        }
        None
    }

    /// Name der Gruppe. Ein Klick darauf ändert ihn für alle.
    fn title(&mut self, ui: &Ui, view: &GroupView) {
        const LABEL: &str = "Name der Gruppe";
        const SIZE: f32 = 30.0;
        let Some(name) = &mut self.renaming else {
            let name = if view.name.is_empty() { "Deine Gruppe" } else { view.name.as_str() };
            let name = ui.shortened(name, 480.0, SIZE);
            let area = Rect::new(26.0, 28.0, ui.width(&name, SIZE) + 28.0, 48.0);
            if ui.editable(area, LABEL, &name, SIZE) {
                self.renaming = Some(view.name.as_str().to_owned());
                self.locking = None;
            }
            ui.text("Zum Umbenennen anklicken", 40.0, 96.0, 14.0, MUTED, Align::Left);
            return;
        };
        ui.text("Gilt für alle in der Gruppe. Esc bricht ab", 40.0, 96.0, 14.0, MUTED, Align::Left);
        let field = (Rect::new(40.0, 28.0, 340.0, 48.0), LABEL);
        let button = (Rect::new(392.0, 28.0, 130.0, 48.0), "Speichern");
        let Some(save) = ui.prompt(field, button, name, MAX_GROUP_NAME_CHARS) else { return };
        if save {
            self.group.rename(std::mem::take(name).into());
        }
        self.renaming = None;
    }

    /// Passwort für den Beitritt aus dem LAN.
    fn password(&mut self, ui: &Ui, view: &GroupView) {
        const LABEL: &str = "Passwort der Gruppe";
        ui.panel(Rect::new(50.0, 580.0, 380.0, 52.0), FIELD);
        let button = Rect::new(318.0, 586.0, 104.0, 40.0);
        let Some(password) = &mut self.locking else {
            let open = view.password.is_empty();
            ui.text("Passwort im LAN", 64.0, 601.0, 13.0, MUTED, Align::Left);
            if open {
                ui.text("keins, jeder kann beitreten", 64.0, 621.0, 14.0, WARNING, Align::Left);
            } else {
                let shown = ui.shortened(view.password.as_str(), 244.0, 16.0);
                ui.text(&shown, 64.0, 622.0, 16.0, TEXT, Align::Left);
            }
            if ui.button(button, if open { "Setzen" } else { "Ändern" }, true) {
                self.locking = Some(view.password.as_str().to_owned());
                self.renaming = None;
                ui.focus_field(LABEL);
            }
            return;
        };
        let field = (Rect::new(56.0, 586.0, 252.0, 40.0), LABEL);
        let Some(save) = ui.prompt(field, (button, "OK"), password, MAX_PASSWORD_CHARS) else {
            return;
        };
        if save {
            self.group.set_password(std::mem::take(password).into());
        }
        self.locking = None;
    }

    fn members(&self, ui: &Ui, view: &GroupView) {
        const ROW: f32 = 36.0;
        ui.card(Rect::new(40.0, 130.0, 400.0, 510.0));
        ui.text("Mitglieder", 60.0, 164.0, 17.0, MUTED, Align::Left);
        for (row, member) in view.members.iter().take(11).enumerate() {
            let y = 200.0 + row as f32 * ROW;
            let (status, status_color) = presence_text(member.presence);
            let online = matches!(member.presence, Presence::Me | Presence::Online(_));
            ui.dot(vec2(68.0, y - 6.0), if online { GOOD } else { status_color });
            let color = if online { TEXT } else { MUTED };
            let offline = member.presence == Presence::Offline;
            let right = if offline { 390.0 } else { 422.0 };
            let free = right - ui.width(&status, 14.0) - 10.0 - 86.0;
            let name = ui.shortened(member.name.as_str(), free, 18.0);
            ui.text(&name, 86.0, y, 18.0, color, Align::Left);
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
        let cell = |index: usize, name: &str, summary: &str, color| {
            let x = 490.0 + (index % COLUMNS) as f32 * (CELL.x + GAP);
            let y = top + 48.0 + (index / COLUMNS) as f32 * (CELL.y + GAP);
            ui.panel(Rect::new(x, y, CELL.x, CELL.y), FIELD);
            ui.text(name, x + 14.0, y + 22.0, 18.0, TEXT, Align::Left);
            ui.text(summary, x + 14.0, y + 43.0, 12.0, color, Align::Left);
            (x, y)
        };
        for (index, kind) in GameKind::ALL.into_iter().enumerate() {
            let guide = guide(kind);
            let (x, y) = cell(index, guide.name, guide.summary, MUTED);
            if ui.link(x + 172.0, y + 22.0, "Anleitung") {
                self.explained = Some(kind);
            }
            if ui.button(Rect::new(x + 252.0, y + 4.0, 100.0, 26.0), "Starten", true) {
                self.group.start_match(kind);
            }
        }

        // Kein Spiel, aber der Platz daneben ist frei.
        let (summary, active) = self.files.summary(view);
        let color = if active { GOOD } else { MUTED };
        let (x, y) = cell(GameKind::ALL.len(), "Dateien", &summary, color);
        if ui.button(Rect::new(x + 252.0, y + 4.0, 100.0, 26.0), "Öffnen", true) {
            self.sharing = true;
        }

        let rows = (GameKind::ALL.len() + 1).div_ceil(COLUMNS) as f32;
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
        transferring: bool,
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
        let mut fetch = newer
            .is_some_and(|(_, version)| idle && !transferring && version.updates_unasked(self.own));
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
                if transferring {
                    line("Update ist bereit", 32.0, TEXT);
                    line("Startet neu, sobald keine Dateien mehr übertragen werden", 58.0, MUTED);
                    if !ui.button(button, "Neu starten", true) {
                        return (below, None);
                    }
                }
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

    /// Die letzte Meldung, solange sie noch neu ist.
    fn notice<'a>(&mut self, view: &'a GroupView) -> Option<&'a str> {
        let notice = view.notice.as_ref()?;
        let (_, since) = *match &mut self.notice {
            Some(shown) if shown.0 == notice.number => shown,
            shown => shown.insert((notice.number, get_time())),
        };
        (get_time() - since < NOTICE_SECONDS).then_some(notice.text.as_str())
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
