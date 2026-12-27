//! Tastaturbedienung: welches Bedienelement den Fokus hat und wohin er wandert.
//!
//! Die Oberfläche wird in jedem Bild neu aufgebaut. Dabei meldet sich jedes
//! benutzbare Element an; Tasten wirken auf die Elemente des vorigen Bildes.

use std::hash::{DefaultHasher, Hash, Hasher};

use macroquad::math::Rect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Schaltfläche, Link oder Auswahlkästchen.
    Button,
    /// Einstellung mit mehreren Werten. ← und → ändern sie, statt den Fokus zu bewegen.
    Value,
    /// Eingabefeld. Es zeigt seinen Fokus immer, und die Leertaste ist Text.
    Field,
    /// Spielfläche. Pfeiltasten gehören dem Spiel, hinaus geht es mit Tab.
    Canvas,
    /// Spielfläche eines Echtzeitspiels. Ihm gehört zusätzlich die Leertaste, auch
    /// wenn der Fokus auf einer Schaltfläche daneben steht: Wer mitten im Spiel eine
    /// Bombe legt, soll damit nichts anderes auslösen.
    Arcade,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Next,
    Previous,
    Left,
    Right,
    Up,
    Down,
}

/// Was seit dem letzten Bild eingegeben wurde.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Keys {
    pub step: Option<Step>,
    /// Dasselbe mit WASD. Es zählt nur, wo nichts steht, dem diese Buchstaben gehören.
    pub letter: Option<Step>,
    pub enter: bool,
    pub space: bool,
    /// Die Maus wurde bewegt oder geklickt.
    pub mouse: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct State {
    pub focused: bool,
    pub activated: bool,
    /// Zum vorigen (−1) oder zum nächsten Wert (1), nur bei [`Kind::Value`].
    pub change: i8,
}

/// Hash der Beschriftung und laufende Nummer unter gleich beschrifteten Elementen.
type Id = (u64, usize);

#[derive(Debug, Clone, Copy)]
struct Widget {
    id: Id,
    area: Rect,
    kind: Kind,
}

#[derive(Debug, Default)]
pub(crate) struct Focus {
    scene: &'static str,
    /// Ohne Auswahl gilt das erste Element.
    current: Option<Widget>,
    widgets: Vec<Widget>,
    /// Ob gerade mit der Tastatur bedient wird und der Fokus sichtbar ist.
    keyboard: bool,
    activate: bool,
    change: i8,
}

impl Focus {
    /// Beginnt ein neues Bild.
    pub(crate) fn begin(&mut self, keys: Keys) {
        let capacity = self.widgets.len();
        let widgets = std::mem::replace(&mut self.widgets, Vec::with_capacity(capacity));
        self.activate = false;
        self.change = 0;
        if keys.mouse {
            self.keyboard = false;
        }
        if let Some(current) = &self.current {
            // Verschwindet das Element, übernimmt das nächstgelegene.
            let same = widgets.iter().find(|widget| widget.id == current.id);
            self.current = same.or_else(|| nearest(&widgets, current.area)).copied();
        }
        let Some(focused) = self.current.or(widgets.first().copied()) else { return };

        let keeps_arrows = matches!(focused.kind, Kind::Canvas | Kind::Arcade);
        let plain = |widget: &Widget| matches!(widget.kind, Kind::Button | Kind::Value);
        let wanted = keys.step.or(keys.letter.filter(|_| widgets.iter().all(plain)));
        let change = match wanted {
            Some(Step::Left) if focused.kind == Kind::Value => -1,
            Some(Step::Right) if focused.kind == Kind::Value => 1,
            _ => 0,
        };
        let step = match wanted {
            Some(Step::Next | Step::Previous) => wanted,
            Some(_) if !keeps_arrows && change == 0 => wanted,
            None if keys.enter && focused.kind == Kind::Field => Some(Step::Next),
            _ => None,
        };
        let space_is_taken =
            focused.kind == Kind::Field || widgets.iter().any(|widget| widget.kind == Kind::Arcade);
        let pressed = keys.enter || (keys.space && !space_is_taken);
        if wanted.is_none() && !pressed {
            return;
        }
        // Der erste Tastendruck zeigt nur, wo man ist. So löst niemand blind etwas aus.
        let was_visible = self.keyboard || focused.kind == Kind::Field;
        self.keyboard = true;
        self.current = match step {
            Some(step) if was_visible || keeps_arrows => target(&widgets, &focused, step).copied(),
            _ => None,
        }
        .or(Some(focused));
        self.activate = step.is_none() && pressed && was_visible;
        self.change = if was_visible { change } else { 0 };
    }

    /// Zeigt den Fokus, ohne ihn zu bewegen.
    pub(crate) fn show(&mut self) {
        self.keyboard = true;
    }

    /// Nennt die aktuelle Ansicht. In einer neuen beginnt der Fokus von vorn.
    pub(crate) fn scene(&mut self, name: &'static str) {
        if self.scene != name {
            self.scene = name;
            self.current = None;
            self.activate = false;
            self.change = 0;
        }
    }

    /// Meldet ein benutzbares Element an.
    pub(crate) fn add(&mut self, label: &str, area: Rect, kind: Kind) -> State {
        let mut hasher = DefaultHasher::new();
        label.hash(&mut hasher);
        let label = hasher.finish();
        let number = self.widgets.iter().filter(|widget| widget.id.0 == label).count();
        let widget = Widget { id: (label, number), area, kind };
        let focused = match self.current {
            Some(current) => current.id == widget.id,
            None => self.widgets.is_empty(),
        };
        self.widgets.push(widget);
        let change = if focused { self.change } else { 0 };
        State { focused, activated: focused && self.activate, change }
    }

    /// Das zuletzt angemeldete Element wurde angeklickt.
    pub(crate) fn select_last(&mut self) {
        self.current = self.widgets.last().copied();
    }

    pub(crate) fn is_visible(&self) -> bool {
        self.keyboard
    }
}

fn target<'a>(widgets: &'a [Widget], from: &Widget, step: Step) -> Option<&'a Widget> {
    let index = widgets.iter().position(|widget| widget.id == from.id)?;
    match step {
        Step::Next => widgets.get(index + 1).or(widgets.first()),
        Step::Previous => index.checked_sub(1).map_or(widgets.last(), |i| widgets.get(i)),
        _ => widgets
            .iter()
            .filter_map(|widget| Some((widget, distance(from.area, widget.area, step)?)))
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(widget, _)| widget),
    }
}

/// Entfernung in Pfeilrichtung. Seitlicher Versatz zählt mehrfach, damit der
/// Fokus möglichst in der Zeile oder Spalte bleibt.
fn distance(from: Rect, to: Rect, step: Step) -> Option<f32> {
    let across = gap(from.x, from.right(), to.x, to.right());
    let along = gap(from.y, from.bottom(), to.y, to.bottom());
    let (ahead, forward, sideways) = match step {
        Step::Left => (to.right() <= from.x, across, along),
        Step::Right => (to.x >= from.right(), across, along),
        Step::Up => (to.bottom() <= from.y, along, across),
        Step::Down => (to.y >= from.bottom(), along, across),
        Step::Next | Step::Previous => return None,
    };
    ahead.then_some(forward + 3.0 * sideways)
}

/// Abstand zweier Strecken; 0, wenn sie sich überdecken.
fn gap(from: f32, to: f32, other_from: f32, other_to: f32) -> f32 {
    (other_from - to).max(from - other_to).max(0.0)
}

fn nearest(widgets: &[Widget], area: Rect) -> Option<&Widget> {
    let distance = |widget: &Widget| widget.area.center().distance_squared(area.center());
    widgets.iter().min_by(|a, b| distance(a).total_cmp(&distance(b)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: (&str, Rect, Kind) = ("Name", Rect::new(0.0, 0.0, 100.0, 20.0), Kind::Field);
    const CREATE: (&str, Rect, Kind) = ("Neu", Rect::new(0.0, 30.0, 100.0, 20.0), Kind::Button);
    const JOIN: (&str, Rect, Kind) = ("Code", Rect::new(0.0, 60.0, 100.0, 20.0), Kind::Button);
    const NEARBY: (&str, Rect, Kind) = ("LAN", Rect::new(200.0, 28.0, 100.0, 20.0), Kind::Button);
    const MENU: [(&str, Rect, Kind); 4] = [NAME, CREATE, JOIN, NEARBY];

    /// Zeichnet ein Bild und liefert das fokussierte und das ausgelöste Element.
    fn frame<'a>(
        focus: &mut Focus,
        keys: Keys,
        scene: &'static str,
        widgets: &[(&'a str, Rect, Kind)],
    ) -> (Option<&'a str>, Option<&'a str>) {
        focus.begin(keys);
        focus.scene(scene);
        let mut result = (None, None);
        for &(label, area, kind) in widgets {
            let state = focus.add(label, area, kind);
            if state.focused {
                result.0 = Some(label);
            }
            if state.activated {
                result.1 = Some(label);
            }
        }
        result
    }

    fn step(step: Step) -> Keys {
        Keys { step: Some(step), ..Keys::default() }
    }

    fn letter(step: Step) -> Keys {
        Keys { letter: Some(step), ..Keys::default() }
    }

    fn enter() -> Keys {
        Keys { enter: true, ..Keys::default() }
    }

    #[test]
    fn the_menu_can_be_used_without_a_mouse() {
        let mut focus = Focus::default();
        let mut press = |keys| frame(&mut focus, keys, "menu", &MENU);
        assert_eq!(press(Keys::default()), (Some("Name"), None));
        assert_eq!(press(Keys { space: true, ..Keys::default() }), (Some("Name"), None));
        assert_eq!(press(enter()), (Some("Neu"), None), "Eingabe bestätigt den Namen");
        assert_eq!(press(step(Step::Down)), (Some("Code"), None));
        assert_eq!(press(step(Step::Down)), (Some("Code"), None), "am Rand bleibt er stehen");
        assert_eq!(press(step(Step::Up)), (Some("Neu"), None));
        assert_eq!(press(step(Step::Right)), (Some("LAN"), None));
        assert_eq!(press(step(Step::Next)), (Some("Name"), None), "Tab läuft im Kreis");
        assert_eq!(press(step(Step::Previous)), (Some("LAN"), None));
        assert_eq!(press(enter()), (Some("LAN"), Some("LAN")));
        assert_eq!(press(Keys::default()), (Some("LAN"), None));
    }

    #[test]
    fn nothing_is_triggered_before_the_focus_is_visible() {
        let mut focus = Focus::default();
        let buttons = [CREATE, JOIN];
        let mouse = Keys { mouse: true, ..Keys::default() };
        frame(&mut focus, mouse, "a", &buttons);
        assert_eq!(frame(&mut focus, enter(), "a", &buttons), (Some("Neu"), None));
        assert_eq!(frame(&mut focus, enter(), "a", &buttons), (Some("Neu"), Some("Neu")));
    }

    #[test]
    fn a_new_screen_starts_at_its_first_element() {
        let mut focus = Focus::default();
        frame(&mut focus, Keys::default(), "a", &MENU);
        frame(&mut focus, step(Step::Previous), "a", &MENU);
        // Die Taste gilt noch der alten Ansicht und darf hier nichts auslösen.
        assert_eq!(frame(&mut focus, enter(), "b", &[JOIN, NEARBY]), (Some("Code"), None));
    }

    #[test]
    fn values_change_sideways_and_are_left_up_or_down() {
        const VOLUME: (&str, Rect, Kind) = ("Ton", Rect::new(0.0, 90.0, 100.0, 20.0), Kind::Value);
        const BESIDE: (&str, Rect, Kind) =
            ("Daneben", Rect::new(200.0, 90.0, 100.0, 20.0), Kind::Button);
        let mut focus = Focus::default();
        let mut press = |keys| {
            focus.begin(keys);
            focus.scene("menü");
            let states = [JOIN, VOLUME, BESIDE].map(|(label, area, kind)| {
                let state = focus.add(label, area, kind);
                (state.focused, state.change)
            });
            (states.iter().position(|state| state.0), states.map(|state| state.1))
        };
        press(Keys::default());
        press(step(Step::Down));
        assert_eq!(press(step(Step::Down)), (Some(1), [0; 3]));
        assert_eq!(press(step(Step::Right)), (Some(1), [0, 1, 0]));
        assert_eq!(press(letter(Step::Left)), (Some(1), [0, -1, 0]));
        assert_eq!(press(Keys::default()), (Some(1), [0; 3]), "ein Druck zählt einmal");
        assert_eq!(press(step(Step::Up)), (Some(0), [0; 3]));
    }

    #[test]
    fn letters_move_the_focus_only_among_buttons() {
        let mut focus = Focus::default();
        let buttons = [CREATE, JOIN];
        focus.show();
        frame(&mut focus, Keys::default(), "a", &buttons);
        assert_eq!(frame(&mut focus, letter(Step::Down), "a", &buttons).0, Some("Code"));
        assert_eq!(frame(&mut focus, letter(Step::Up), "a", &buttons).0, Some("Neu"));
        // Neben einem Eingabefeld oder einer Spielfläche gehören sie dieser.
        for kind in [Kind::Field, Kind::Canvas, Kind::Arcade] {
            let widgets = [CREATE, JOIN, ("Fläche", Rect::new(0.0, 90.0, 9.0, 9.0), kind)];
            frame(&mut focus, Keys::default(), "b", &widgets);
            assert_eq!(frame(&mut focus, letter(Step::Down), "b", &widgets).0, Some("Neu"));
        }
    }

    #[test]
    fn games_keep_the_arrow_keys() {
        let mut focus = Focus::default();
        let board = ("Brett", Rect::new(0.0, 0.0, 300.0, 100.0), Kind::Canvas);
        let again = ("Nochmal", Rect::new(100.0, 110.0, 100.0, 20.0), Kind::Button);
        let back = ("Zurück", Rect::new(400.0, 110.0, 100.0, 20.0), Kind::Button);
        let mut press = |keys, widgets: &[_]| frame(&mut focus, keys, "spiel", widgets);
        press(Keys::default(), &[board, back]);
        for direction in [Step::Down, Step::Right] {
            assert_eq!(press(step(direction), &[board, back]).0, Some("Brett"));
        }
        assert_eq!(press(enter(), &[board, back]).1, Some("Brett"));
        // Nach der Partie liegt „Nochmal“ bereit, danach wieder das Brett.
        press(Keys::default(), &[again, back]);
        assert_eq!(press(Keys::default(), &[again, back]).0, Some("Nochmal"));
        press(Keys::default(), &[board, back]);
        assert_eq!(press(Keys::default(), &[board, back]).0, Some("Brett"));
        assert_eq!(press(step(Step::Next), &[board, back]).0, Some("Zurück"));
    }

    #[test]
    fn real_time_games_keep_the_space_bar() {
        let mut focus = Focus::default();
        let field = ("Arena", Rect::new(0.0, 0.0, 300.0, 100.0), Kind::Arcade);
        let back = ("Zurück", Rect::new(400.0, 110.0, 100.0, 20.0), Kind::Button);
        let space = Keys { space: true, ..Keys::default() };
        let mut press = |keys| frame(&mut focus, keys, "spiel", &[field, back]);
        press(Keys::default());
        assert_eq!(press(step(Step::Next)).0, Some("Zurück"));
        assert_eq!(press(space), (Some("Zurück"), None), "die Leertaste legt nur Bomben");
        assert_eq!(press(enter()), (Some("Zurück"), Some("Zurück")));
        assert_eq!(press(step(Step::Up)).0, Some("Arena"));
        assert_eq!(press(step(Step::Down)).0, Some("Arena"), "Pfeiltasten steuern die Figur");
    }
}
