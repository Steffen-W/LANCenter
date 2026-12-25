//! Kleine Bedienelemente auf einer virtuellen Fläche von 1280 × 720, die sich
//! jeder Fenstergröße anpasst. Alles lässt sich mit Maus oder Tastatur bedienen.

use std::{
    cell::{Cell, RefCell},
    time::Duration,
};

mod focus;

use lancenter_arena::{WORLD_HEIGHT, WORLD_WIDTH};
use lancenter_net::{MAX_NAME_CHARS, PlayerName, Presence};
use macroquad::prelude::*;

use self::focus::{Focus, Keys, Kind, State, Step};

pub(crate) const BACKGROUND: Color = Color::new(0.07, 0.08, 0.11, 1.0);
pub(crate) const PANEL: Color = Color::new(0.12, 0.14, 0.19, 1.0);
pub(crate) const TEXT: Color = Color::new(0.93, 0.94, 0.97, 1.0);
pub(crate) const MUTED: Color = Color::new(0.60, 0.64, 0.72, 1.0);
pub(crate) const GOOD: Color = Color::new(0.38, 0.82, 0.53, 1.0);
pub(crate) const WARNING: Color = Color::new(1.0, 0.74, 0.35, 1.0);
const ACCENT: Color = Color::new(0.22, 0.46, 0.92, 1.0);
const ACCENT_HOVER: Color = Color::new(0.31, 0.55, 1.0, 1.0);
pub(crate) const FIELD: Color = Color::new(0.18, 0.21, 0.28, 1.0);

/// So lange nach der letzten Eingabe oder Bewegung wird jedes Bild gezeichnet.
const ACTIVE_SECONDS: f64 = 1.0;
/// Danach liegt zwischen zwei Bildern diese Pause. Kurz genug, dass niemand sie bemerkt,
/// wenn es weitergeht, und bei 60 Hz sicher vor dem übernächsten Bildwechsel zu Ende: Das
/// ergibt 30 Bilder pro Sekunde. `blocking_event_loop` von miniquad scheidet aus: Unter Windows
/// und X11 weckt es das Fenster nur bei Eingaben, nicht bei Nachrichten aus dem Netz.
const IDLE_PAUSE: Duration = Duration::from_millis(25);

const FONT: &[u8] = include_bytes!("../../assets/DejaVuSans.ttf");

pub(crate) struct Ui {
    font: Font,
    scale: f32,
    offset: Vec2,
    active_until: Cell<f64>,
    focus: RefCell<Focus>,
    mouse: Vec2,
    /// Eingegebene Zeichen dieses Bildes.
    typed: String,
    /// Wann eine gehaltene Rücktaste das nächste Zeichen löscht.
    next_erase: f64,
    erase: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Align {
    Left,
    Center,
    Right,
}

impl Ui {
    pub(crate) fn new() -> Self {
        let font = load_ttf_font_from_bytes(FONT).expect("mitgelieferte Schrift ist gültig");
        Self {
            font,
            scale: 1.0,
            offset: Vec2::ZERO,
            active_until: Cell::new(0.0),
            focus: RefCell::default(),
            mouse: mouse_position().into(),
            typed: String::new(),
            next_erase: 0.0,
            erase: false,
        }
    }

    pub(crate) fn begin_frame(&mut self) {
        let screen = vec2(screen_width(), screen_height());
        self.scale = (screen.x / WORLD_WIDTH).min(screen.y / WORLD_HEIGHT).max(0.1);
        self.offset = (screen - vec2(WORLD_WIDTH, WORLD_HEIGHT) * self.scale) / 2.0;
        clear_background(BACKGROUND);
        self.read_keyboard();
    }

    /// Etwas bewegt sich, also vorerst jedes Bild zeichnen.
    pub(crate) fn animate(&self) {
        self.active_until.set(get_time() + ACTIVE_SECONDS);
    }

    /// Schont Prozessor und Akku, solange nichts passiert.
    pub(crate) fn end_frame(&self) {
        if get_time() >= self.active_until.get() {
            std::thread::sleep(IDLE_PAUSE);
        }
    }

    fn read_keyboard(&mut self) {
        /// Pause, bis eine gehaltene Rücktaste weiterlöscht, und Abstand danach.
        const ERASE_DELAY: f64 = 0.45;
        const ERASE_INTERVAL: f64 = 0.04;

        let mouse = Vec2::from(mouse_position());
        let moved = mouse != self.mouse || is_mouse_button_pressed(MouseButton::Left);
        self.mouse = mouse;
        if moved
            || is_mouse_button_down(MouseButton::Left)
            || !get_keys_down().is_empty()
            || !get_keys_pressed().is_empty()
        {
            self.animate();
        }
        let shift = is_key_down(KeyCode::LeftShift) || is_key_down(KeyCode::RightShift);
        // Alt+Tab wechselt nur das Fenster.
        let tab = is_key_pressed(KeyCode::Tab) && !is_key_down(KeyCode::LeftAlt);
        let step = [
            (tab && shift, Step::Previous),
            (tab, Step::Next),
            (is_key_pressed(KeyCode::Left), Step::Left),
            (is_key_pressed(KeyCode::Right), Step::Right),
            (is_key_pressed(KeyCode::Up), Step::Up),
            (is_key_pressed(KeyCode::Down), Step::Down),
        ];
        self.focus.get_mut().begin(Keys {
            step: step.into_iter().find_map(|(pressed, step)| pressed.then_some(step)),
            enter: is_key_pressed(KeyCode::Enter) || is_key_pressed(KeyCode::KpEnter),
            space: is_key_pressed(KeyCode::Space),
            mouse: moved,
        });

        // Immer abholen, sonst landen alte Zeichen später im Namensfeld.
        self.typed.clear();
        while let Some(c) = get_char_pressed() {
            if !command_key() {
                self.typed.push(c);
            }
        }
        let now = get_time();
        let first = is_key_pressed(KeyCode::Backspace);
        self.erase = first || (is_key_down(KeyCode::Backspace) && now >= self.next_erase);
        if self.erase {
            self.next_erase = now + if first { ERASE_DELAY } else { ERASE_INTERVAL };
        }
    }

    /// Nennt die aktuelle Ansicht, damit der Fokus in jeder von vorn beginnt.
    pub(crate) fn scene(&self, name: &'static str) {
        self.focus.borrow_mut().scene(name);
    }

    /// Ob gerade mit der Tastatur bedient wird.
    pub(crate) fn by_keyboard(&self) -> bool {
        self.focus.borrow().is_visible()
    }

    /// Meldet eine Spielfläche an, die Pfeiltasten und Eingabetaste bekommt.
    pub(crate) fn canvas(&self, label: &str, area: Rect) -> State {
        self.focus.borrow_mut().add(label, area, Kind::Canvas)
    }

    /// Meldet ein Element an. Liefert, ob es hervorgehoben ist und ob es
    /// angeklickt oder mit der Tastatur ausgelöst wurde.
    fn interact(&self, label: &str, area: Rect) -> (bool, bool) {
        let state = self.focus.borrow_mut().add(label, area, Kind::Button);
        let clicked = self.clicked(area);
        if clicked {
            self.focus.borrow_mut().select_last();
        }
        if self.by_keyboard() {
            if state.focused {
                let frame = Rect::new(area.x - 4.0, area.y - 4.0, area.w + 8.0, area.h + 8.0);
                self.outline(frame, TEXT);
            }
            (state.focused, state.activated)
        } else {
            (self.hovered(area), clicked)
        }
    }

    pub(crate) fn panel(&self, area: Rect, color: Color) {
        let r = self.to_screen(area);
        draw_rectangle(r.x, r.y, r.w, r.h, color);
    }

    pub(crate) fn outline(&self, area: Rect, color: Color) {
        let r = self.to_screen(area);
        draw_rectangle_lines(r.x, r.y, r.w, r.h, 2.0 * self.scale, color);
    }

    pub(crate) fn circle(&self, center: Vec2, radius: f32, color: Color) {
        let center = self.offset + center * self.scale;
        draw_poly(center.x, center.y, 48, radius * self.scale, 0.0, color);
    }

    pub(crate) fn ring(&self, center: Vec2, radius: f32, color: Color) {
        let center = self.offset + center * self.scale;
        draw_poly_lines(center.x, center.y, 48, radius * self.scale, 0.0, 5.0 * self.scale, color);
    }

    /// Kleiner Punkt vor einem Listeneintrag.
    pub(crate) fn dot(&self, center: Vec2, color: Color) {
        self.circle(center, 5.0, color);
    }

    pub(crate) fn clicked(&self, area: Rect) -> bool {
        self.hovered(area) && is_mouse_button_pressed(MouseButton::Left)
    }

    /// Unauffällige Schaltfläche als Text; `y` ist die Grundlinie.
    pub(crate) fn link(&self, x: f32, y: f32, label: &str) -> bool {
        let area = Rect::new(x, y - 18.0, self.text_width(label, 14.0) / self.scale, 26.0);
        let (highlighted, pressed) = self.interact(label, area);
        let color = if highlighted { TEXT } else { MUTED };
        self.text(label, x, y, 14.0, color, Align::Left);
        pressed
    }

    /// Unauffällige Schaltfläche mit einem einzelnen Zeichen.
    pub(crate) fn small_button(&self, area: Rect, label: &str) -> bool {
        let (highlighted, pressed) = self.interact(label, area);
        let color = if highlighted { TEXT } else { MUTED };
        let (x, y) = (area.x + area.w / 2.0, area.y + area.h / 2.0 + 6.0);
        self.text(label, x, y, 18.0, color, Align::Center);
        pressed
    }

    pub(crate) fn progress(&self, area: Rect, done: u64, total: u64) {
        let fraction = if total == 0 { 0.0 } else { (done as f64 / total as f64) as f32 };
        self.panel(area, FIELD);
        self.panel(Rect { w: area.w * fraction.clamp(0.0, 1.0), ..area }, GOOD);
        let label = format!("{:.1} von {:.1} MB", done as f64 / 1e6, total as f64 / 1e6);
        let (x, y) = (area.x + area.w / 2.0, area.y + area.h + 24.0);
        self.text(&label, x, y, 15.0, MUTED, Align::Center);
    }

    /// Einzeiliger Text; `y` ist die Grundlinie.
    pub(crate) fn text(&self, text: &str, x: f32, y: f32, size: f32, color: Color, align: Align) {
        let shift = match align {
            Align::Left => 0.0,
            Align::Center => self.text_width(text, size) / 2.0,
            Align::Right => self.text_width(text, size),
        };
        let font_size = self.font_size(size);
        draw_text_ex(
            text,
            (self.offset.x + x * self.scale - shift).round(),
            (self.offset.y + y * self.scale).round(),
            TextParams { font: Some(&self.font), font_size, color, ..Default::default() },
        );
    }

    pub(crate) fn button(&self, area: Rect, label: &str, enabled: bool) -> bool {
        let (highlighted, pressed) =
            if enabled { self.interact(label, area) } else { (false, false) };
        self.panel(
            area,
            if !enabled {
                FIELD
            } else if highlighted {
                ACCENT_HOVER
            } else {
                ACCENT
            },
        );
        let color = if enabled { TEXT } else { MUTED };
        self.text(
            label,
            area.x + area.w / 2.0,
            area.y + area.h / 2.0 + 7.0,
            20.0,
            color,
            Align::Center,
        );
        pressed
    }

    pub(crate) fn checkbox(&self, x: f32, y: f32, label: &str, value: &mut bool) {
        const SIZE: f32 = 22.0;
        let area = Rect::new(x, y, 480.0, SIZE);
        let square = Rect::new(x, y, SIZE, SIZE);
        let (highlighted, pressed) = self.interact(label, area);
        if pressed {
            *value = !*value;
        }
        self.panel(square, FIELD);
        if *value {
            self.panel(Rect::new(x + 5.0, y + 5.0, SIZE - 10.0, SIZE - 10.0), GOOD);
        }
        if highlighted {
            self.outline(square, ACCENT_HOVER);
        }
        self.text(label, x + SIZE + 12.0, y + 17.0, 17.0, TEXT, Align::Left);
    }

    pub(crate) fn name_field(&self, area: Rect, value: &mut String) {
        let mut state = self.focus.borrow_mut().add("Name", area, Kind::Field);
        if self.clicked(area) {
            self.focus.borrow_mut().select_last();
            state.focused = true;
        }
        self.panel(area, FIELD);
        let mut cursor = "";
        if state.focused {
            for c in self.typed.chars().filter(|&c| PlayerName::is_allowed(c)) {
                if value.chars().count() < MAX_NAME_CHARS {
                    value.push(c);
                }
            }
            if self.erase {
                value.pop();
            }
            self.outline(area, ACCENT);
            cursor = if get_time().fract() < 0.5 { "|" } else { "" };
        }
        let baseline = area.y + area.h / 2.0 + 7.0;
        self.text(&format!("{value}{cursor}"), area.x + 14.0, baseline, 20.0, TEXT, Align::Left);
    }

    /// Mauszeiger auf der virtuellen Fläche.
    pub(crate) fn pointer(&self) -> Vec2 {
        (self.mouse - self.offset) / self.scale
    }

    pub(crate) fn hovered(&self, area: Rect) -> bool {
        self.to_screen(area).contains(mouse_position().into())
    }

    fn font_size(&self, size: f32) -> u16 {
        (size * self.scale).round().max(6.0) as u16
    }

    /// Breite in Bildpunkten des Fensters.
    fn text_width(&self, text: &str, size: f32) -> f32 {
        measure_text(text, Some(&self.font), self.font_size(size), 1.0).width
    }

    fn to_screen(&self, area: Rect) -> Rect {
        Rect::new(
            self.offset.x + area.x * self.scale,
            self.offset.y + area.y * self.scale,
            area.w * self.scale,
            area.h * self.scale,
        )
    }
}

/// Ob die Taste zusammen mit Strg gedrückt wurde, auf dem Mac mit Cmd.
pub(crate) fn shortcut(key: KeyCode) -> bool {
    command_key() && is_key_pressed(key)
}

/// Windows meldet `AltGr` zusätzlich als Strg; damit entstehen aber Zeichen wie @.
fn command_key() -> bool {
    [KeyCode::LeftControl, KeyCode::RightControl, KeyCode::LeftSuper, KeyCode::RightSuper]
        .into_iter()
        .any(is_key_down)
        && !is_key_down(KeyCode::RightAlt)
}

/// Verbindung eines Mitglieds in Worten.
pub(crate) fn presence_text(presence: Presence) -> (String, Color) {
    match presence {
        Presence::Me => ("du".into(), MUTED),
        Presence::Online(None) => ("verbunden".into(), GOOD),
        Presence::Online(Some(link)) => {
            let ping = link.ping.as_millis();
            if link.relayed {
                (format!("Relay · {ping} ms"), WARNING)
            } else {
                (format!("direkt · {ping} ms"), GOOD)
            }
        }
        Presence::Interrupted => ("unterbrochen".into(), WARNING),
        Presence::Offline => ("offline".into(), MUTED),
        Presence::OtherVersion(version) => (format!("Version {version}"), WARNING),
    }
}
