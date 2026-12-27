//! Das Menü, das Esc in jedem Spiel öffnet. Das Spiel läuft dahinter weiter und merkt
//! davon nichts: Solange das Menü offen ist, bleibt es stumm, siehe [`Ui::mute`].

use lancenter_games::{
    Board, Move, chess,
    ludo::{self, SeatState},
};
use lancenter_net::{GameKind, Stage};
use lancenter_realtime::PlayerId;
use macroquad::prelude::*;

use crate::{
    guide::guide,
    scene::palette::{MUTED, TEXT},
    settings::Settings,
    ui::{Align, CONFIRM_SECONDS, Ui, is_confirming},
};

/// Einträge in der Reihenfolge, in der sie im Menü stehen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entry {
    Resume,
    Guide,
    Volume,
    Camera,
    Abort,
    Resign,
    Leave,
}

impl Entry {
    const ALL: [Self; 7] = [
        Self::Resume,
        Self::Guide,
        Self::Volume,
        Self::Camera,
        Self::Abort,
        Self::Resign,
        Self::Leave,
    ];

    fn label(self, asked: bool) -> &'static str {
        match self {
            Self::Resume => "Weiter",
            Self::Guide => "Anleitung",
            Self::Volume => "Lautstärke",
            Self::Camera => "Kamera",
            Self::Abort if asked => "Wirklich abbrechen?",
            Self::Abort => "Runde abbrechen",
            Self::Resign if asked => "Wirklich aufgeben?",
            Self::Resign => "Aufgeben",
            Self::Leave if asked => "Wirklich verlassen?",
            Self::Leave => "Spiel verlassen",
        }
    }
}

/// Was das Menü gerade anbietet. Ein neues Spiel braucht nur einen Zweig in [`Self::new`].
#[derive(Debug, Default)]
pub(crate) struct Offer {
    /// `None`, solange der Beitritt noch läuft.
    game: Option<GameKind>,
    camera: bool,
    abort: bool,
    /// Zug, mit dem man aufgibt.
    resign: Option<Move>,
    /// Ob das Verlassen nachfragt, weil andere noch mit einem spielen.
    leave_asks: bool,
}

impl Offer {
    /// `me` ist der eigene Platz, für Zuschauer `None`; `running`, ob gerade eine Partie oder
    /// Runde läuft.
    pub(crate) fn new(
        game: GameKind,
        stage: &Stage,
        me: Option<PlayerId>,
        hosts: bool,
        running: bool,
    ) -> Self {
        let plays = me.is_some();
        let abort = hosts && running;
        let resign = |action| (plays && running).then_some(action);
        let offer = Self { game: Some(game), leave_asks: plays, ..Self::default() };
        match stage {
            Stage::Arena => Self { abort, ..offer },
            Stage::Scrapyard => offer,
            Stage::Derby | Stage::Race => Self { camera: plays, abort, ..offer },
            Stage::Board(board) => {
                let resign = match board {
                    Board::ConnectFour(_) => None,
                    Board::Chess(_) => resign(Move::Chess(chess::Action::Resign)),
                    // Wer schon im Ziel oder ausgestiegen ist, hat nichts mehr aufzugeben.
                    Board::Ludo(game) => game
                        .as_ref()
                        .zip(me)
                        .and_then(|(game, me)| Some(game.state(game.seat(me.0.into())?)))
                        .filter(|&state| state == SeatState::Playing)
                        .and_then(|_| resign(Move::Ludo(ludo::Action::Retire))),
                };
                Self { resign, leave_asks: plays && running, ..offer }
            }
        }
    }

    fn entries(&self) -> Vec<Entry> {
        let offered = |entry: &Entry| match entry {
            Entry::Resume | Entry::Volume | Entry::Leave => true,
            Entry::Guide => self.game.is_some(),
            Entry::Camera => self.camera,
            Entry::Abort => self.abort,
            Entry::Resign => self.resign.is_some(),
        };
        Entry::ALL.into_iter().filter(offered).collect()
    }

    fn asks(&self, entry: Entry) -> bool {
        match entry {
            Entry::Abort | Entry::Resign => true,
            Entry::Leave => self.leave_asks,
            Entry::Resume | Entry::Guide | Entry::Volume | Entry::Camera => false,
        }
    }
}

/// Was im Menü gewählt wurde und nicht das Menü selbst betrifft.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Choice {
    AbortRound,
    Resign(Move),
    Leave,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Entries,
    Guide,
}

/// Wohin Esc führt: ins Menü, sonst eine Ebene zurück.
fn escape(page: Option<Page>) -> Option<Page> {
    match page {
        None | Some(Page::Guide) => Some(Page::Entries),
        Some(Page::Entries) => None,
    }
}

#[derive(Debug, Default)]
pub(crate) struct Pause {
    page: Option<Page>,
    /// Eintrag, der auf den zweiten Druck wartet, und seit wann.
    asked: Option<(Entry, f64)>,
    /// Wo der Mauszeiger stand, als das Spiel verstummte; `None`, solange es zuhört.
    rest: Option<Vec2>,
}

impl Pause {
    /// Vor dem Spiel aufzurufen: Danach zeichnet es sich, stumm oder nicht.
    pub(crate) fn begin(&mut self, ui: &Ui) {
        if ui.key_pressed(KeyCode::Escape) {
            self.turn_to(escape(self.page));
        }
        ui.scene(match self.page {
            None => "Spiel",
            Some(Page::Entries) => "Spielmenü",
            Some(Page::Guide) => "Anleitung",
        });
        // Was „Weiter“ ausgelöst hat, gehört bis zum Loslassen dem Menü. Sonst schösse die
        // Leertaste gleich darauf, oder die Figur liefe zum Mauszeiger.
        if self.page.is_some() || self.rest.is_some() && is_confirming() {
            ui.mute(*self.rest.get_or_insert_with(|| ui.pointer()));
        } else {
            self.rest = None;
        }
    }

    /// Nach dem Spiel aufzurufen: der Hinweis auf das Menü und, wenn es offen ist, das Menü.
    pub(crate) fn show(
        &mut self,
        ui: &Ui,
        settings: &mut Settings,
        offer: &Offer,
    ) -> Option<Choice> {
        let opened = hint(ui);
        ui.unmute();
        if self.page.is_some() {
            Ui::dim();
        }
        match self.page {
            None if opened => self.turn_to(Some(Page::Entries)),
            None => {}
            Some(Page::Guide) => {
                if offer.game.is_none_or(|kind| guide(kind).show(ui)) {
                    self.turn_to(Some(Page::Entries));
                }
            }
            Some(Page::Entries) => {
                let pressed = entries(ui, settings, offer, self.asked(get_time()))?;
                return self.press(pressed, offer, get_time());
            }
        }
        None
    }

    fn turn_to(&mut self, page: Option<Page>) {
        self.page = page;
        self.asked = None;
    }

    /// Eintrag, dessen Rückfrage noch gilt.
    fn asked(&self, now: f64) -> Option<Entry> {
        self.asked.filter(|(_, since)| now - since < CONFIRM_SECONDS).map(|(entry, _)| entry)
    }

    fn press(&mut self, entry: Entry, offer: &Offer, now: f64) -> Option<Choice> {
        if offer.asks(entry) && self.asked(now) != Some(entry) {
            self.asked = Some((entry, now));
            return None;
        }
        self.turn_to((entry == Entry::Guide).then_some(Page::Guide));
        match entry {
            Entry::Abort => Some(Choice::AbortRound),
            Entry::Resign => offer.resign.map(Choice::Resign),
            Entry::Leave => Some(Choice::Leave),
            Entry::Resume | Entry::Guide | Entry::Volume | Entry::Camera => None,
        }
    }
}

/// Der Hinweis unten rechts. Mit der Maus öffnet er das Menü auch selbst.
fn hint(ui: &Ui) -> bool {
    const LABEL: &str = "Esc: Menü";
    let area = Rect::new(1160.0, 668.0, 100.0, 32.0);
    // Ohne Tafel wäre er vor hellem Boden nicht zu lesen.
    ui.card(area);
    ui.link(area.center().x - ui.width(LABEL, 14.0) / 2.0, area.y + 21.0, LABEL)
}

/// Zeichnet das Menü. Einstellungen ändert es gleich selbst; liefert die ausgelöste Schaltfläche.
fn entries(ui: &Ui, settings: &mut Settings, offer: &Offer, asked: Option<Entry>) -> Option<Entry> {
    const WIDTH: f32 = 420.0;
    const ROW: f32 = 44.0;
    const GAP: f32 = 12.0;
    /// Platz über und unter den Einträgen.
    const HEAD: f32 = 76.0;
    const FOOT: f32 = 44.0;
    const PADDING: f32 = 30.0;
    let entries = offer.entries();
    let height = HEAD + entries.len() as f32 * (ROW + GAP) - GAP + FOOT;
    let card = Rect::new(640.0 - WIDTH / 2.0, 360.0 - height / 2.0, WIDTH, height);
    ui.card(card);
    let title = offer.game.map_or("Menü", |kind| guide(kind).name);
    ui.text(title, card.center().x, card.y + 46.0, 26.0, TEXT, Align::Center);
    let mut pressed = None;
    let mut row = Rect::new(card.x + PADDING, card.y + HEAD, WIDTH - 2.0 * PADDING, ROW);
    for entry in entries {
        let label = entry.label(asked == Some(entry));
        match entry {
            Entry::Volume => ui.volume(row, label, 17.0, &mut settings.volume),
            Entry::Camera => {
                let shown = if settings.chase_camera { "fährt mit" } else { "Übersicht" };
                settings.chase_camera ^= ui.toggle(row, label, 17.0, shown);
            }
            _ => {
                if ui.button(row, label, true) {
                    pressed = Some(entry);
                }
            }
        }
        row.y += ROW + GAP;
    }
    let keys = "↑ ↓ wählen, ← → ändern, Eingabe bestätigt, Esc zurück";
    ui.text(keys, card.center().x, card.bottom() - 17.0, 13.0, MUTED, Align::Center);
    pressed
}

#[cfg(test)]
mod tests {
    use lancenter_games::{BoardKind, Side};

    use super::*;

    const ME: Option<PlayerId> = Some(PlayerId(1));

    fn board(kind: BoardKind) -> (GameKind, Stage) {
        let mut board = Board::new(kind, Side::One);
        board.begin(2);
        (GameKind::Board(kind), Stage::Board(board))
    }

    /// Einträge zwischen denen, die es immer gibt.
    fn extras(offer: &Offer) -> Vec<Entry> {
        let entries = offer.entries();
        let [Entry::Resume, Entry::Guide, Entry::Volume, extras @ .., Entry::Leave] =
            entries.as_slice()
        else {
            panic!("feste Einträge fehlen: {entries:?}")
        };
        extras.to_vec()
    }

    #[test]
    fn each_game_offers_only_what_it_knows() {
        let extras_of = |(game, stage): (GameKind, Stage), hosts, running| {
            extras(&Offer::new(game, &stage, ME, hosts, running))
        };
        assert_eq!(extras_of(board(BoardKind::ConnectFour), true, true), []);
        assert_eq!(extras_of(board(BoardKind::Chess), true, true), [Entry::Resign]);
        assert_eq!(extras_of(board(BoardKind::Ludo), true, true), [Entry::Resign]);
        assert_eq!(extras_of((GameKind::Arena, Stage::Arena), true, true), [Entry::Abort]);
        assert_eq!(extras_of((GameKind::Scrapyard, Stage::Scrapyard), true, true), []);
        for vehicles in [(GameKind::Derby, Stage::Derby), (GameKind::Race, Stage::Race)] {
            let all = [Entry::Camera, Entry::Abort];
            assert_eq!(extras_of(vehicles.clone(), true, true), all);
            assert_eq!(extras_of(vehicles.clone(), true, false), [Entry::Camera]);
            assert_eq!(extras_of(vehicles, false, true), [Entry::Camera]);
        }
        assert_eq!(extras_of(board(BoardKind::Chess), true, false), [], "Partie vorbei");
    }

    #[test]
    fn spectators_just_leave() {
        let (game, stage) = board(BoardKind::Ludo);
        let offer = Offer::new(game, &stage, None, false, true);
        assert_eq!(extras(&offer), []);
        let mut pause = Pause { page: Some(Page::Entries), ..Pause::default() };
        assert_eq!(pause.press(Entry::Leave, &offer, 0.0), Some(Choice::Leave));
        assert_eq!(pause.page, None);
    }

    #[test]
    fn nothing_is_given_up_with_a_single_press() {
        let (game, stage) = board(BoardKind::Chess);
        let offer = Offer::new(game, &stage, ME, false, true);
        let mut pause = Pause { page: Some(Page::Entries), ..Pause::default() };
        assert_eq!(pause.press(Entry::Resign, &offer, 0.0), None);
        assert_eq!(pause.press(Entry::Leave, &offer, 1.0), None, "die Frage galt dem Aufgeben");
        assert_eq!(pause.press(Entry::Leave, &offer, 1.0 + CONFIRM_SECONDS), None, "zu spät");
        assert_eq!(pause.press(Entry::Resign, &offer, 5.0), None);
        let resign = Move::Chess(chess::Action::Resign);
        assert_eq!(pause.press(Entry::Resign, &offer, 6.0), Some(Choice::Resign(resign)));
        assert_eq!(pause.page, None, "danach geht es ohne Menü weiter");
    }

    #[test]
    fn escape_goes_back_one_level() {
        assert_eq!(escape(None), Some(Page::Entries));
        assert_eq!(escape(Some(Page::Entries)), None);
        assert_eq!(escape(Some(Page::Guide)), Some(Page::Entries));
    }
}
