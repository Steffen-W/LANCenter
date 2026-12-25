//! Kleine Bedienelemente auf einer virtuellen Fläche von 1280 × 720, die sich
//! jeder Fenstergröße anpasst.

use lancenter_core::{WORLD_HEIGHT, WORLD_WIDTH};
use lancenter_net::{MAX_NAME_CHARS, PlayerName, Presence};
use macroquad::prelude::*;

pub(crate) const BACKGROUND: Color = Color::new(0.07, 0.08, 0.11, 1.0);
pub(crate) const PANEL: Color = Color::new(0.12, 0.14, 0.19, 1.0);
pub(crate) const TEXT: Color = Color::new(0.93, 0.94, 0.97, 1.0);
pub(crate) const MUTED: Color = Color::new(0.60, 0.64, 0.72, 1.0);
pub(crate) const GOOD: Color = Color::new(0.38, 0.82, 0.53, 1.0);
pub(crate) const WARNING: Color = Color::new(1.0, 0.74, 0.35, 1.0);
const ACCENT: Color = Color::new(0.22, 0.46, 0.92, 1.0);
const ACCENT_HOVER: Color = Color::new(0.31, 0.55, 1.0, 1.0);
pub(crate) const FIELD: Color = Color::new(0.18, 0.21, 0.28, 1.0);

const FONT: &[u8] = include_bytes!("../assets/DejaVuSans.ttf");

pub(crate) struct Ui {
    font: Font,
    scale: f32,
    offset: Vec2,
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
        Self { font, scale: 1.0, offset: Vec2::ZERO }
    }

    pub(crate) fn begin_frame(&mut self) {
        let screen = vec2(screen_width(), screen_height());
        self.scale = (screen.x / WORLD_WIDTH).min(screen.y / WORLD_HEIGHT).max(0.1);
        self.offset = (screen - vec2(WORLD_WIDTH, WORLD_HEIGHT) * self.scale) / 2.0;
        clear_background(BACKGROUND);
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
        let width = measure_text(label, Some(&self.font), self.font_size(14.0), 1.0).width;
        let area = Rect::new(x, y - 18.0, width / self.scale, 26.0);
        let color = if self.hovered(area) { TEXT } else { MUTED };
        self.text(label, x, y, 14.0, color, Align::Left);
        self.clicked(area)
    }

    /// Unauffällige Schaltfläche mit einem einzelnen Zeichen.
    pub(crate) fn small_button(&self, area: Rect, label: &str) -> bool {
        let color = if self.hovered(area) { TEXT } else { MUTED };
        let (x, y) = (area.x + area.w / 2.0, area.y + area.h / 2.0 + 6.0);
        self.text(label, x, y, 18.0, color, Align::Center);
        self.clicked(area)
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
        let font_size = self.font_size(size);
        let width = measure_text(text, Some(&self.font), font_size, 1.0).width;
        let shift = match align {
            Align::Left => 0.0,
            Align::Center => width / 2.0,
            Align::Right => width,
        };
        draw_text_ex(
            text,
            (self.offset.x + x * self.scale - shift).round(),
            (self.offset.y + y * self.scale).round(),
            TextParams { font: Some(&self.font), font_size, color, ..Default::default() },
        );
    }

    pub(crate) fn button(&self, area: Rect, label: &str, enabled: bool) -> bool {
        let hovered = enabled && self.hovered(area);
        self.panel(
            area,
            if !enabled {
                FIELD
            } else if hovered {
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
        enabled && self.clicked(area)
    }

    pub(crate) fn checkbox(&self, x: f32, y: f32, label: &str, value: &mut bool) {
        const SIZE: f32 = 22.0;
        let area = Rect::new(x, y, 480.0, SIZE);
        let square = Rect::new(x, y, SIZE, SIZE);
        self.panel(square, FIELD);
        if *value {
            self.panel(Rect::new(x + 5.0, y + 5.0, SIZE - 10.0, SIZE - 10.0), GOOD);
        }
        if self.hovered(area) {
            self.outline(square, ACCENT_HOVER);
            if is_mouse_button_pressed(MouseButton::Left) {
                *value = !*value;
            }
        }
        self.text(label, x + SIZE + 12.0, y + 17.0, 17.0, TEXT, Align::Left);
    }

    /// Eingabefeld für den Namen. Es hat als einziges Feld immer den Fokus.
    pub(crate) fn name_field(&self, area: Rect, value: &mut String) {
        while let Some(c) = get_char_pressed() {
            let shortcut = is_key_down(KeyCode::LeftControl) || is_key_down(KeyCode::LeftSuper);
            if !shortcut && PlayerName::is_allowed(c) && value.chars().count() < MAX_NAME_CHARS {
                value.push(c);
            }
        }
        if is_key_pressed(KeyCode::Backspace) {
            value.pop();
        }
        self.panel(area, FIELD);
        self.outline(area, ACCENT);
        let cursor = if get_time().fract() < 0.5 { "|" } else { "" };
        let baseline = area.y + area.h / 2.0 + 7.0;
        self.text(&format!("{value}{cursor}"), area.x + 14.0, baseline, 20.0, TEXT, Align::Left);
    }

    pub(crate) fn hovered(&self, area: Rect) -> bool {
        self.to_screen(area).contains(mouse_position().into())
    }

    fn font_size(&self, size: f32) -> u16 {
        (size * self.scale).round().max(6.0) as u16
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
