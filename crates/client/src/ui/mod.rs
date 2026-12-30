//! Kleine Bedienelemente auf einer virtuellen Fläche von 1280 × 720, die sich
//! jeder Fenstergröße anpasst. Alles lässt sich mit Maus oder Tastatur bedienen.

use std::{
    cell::{Cell, RefCell, RefMut},
    f32::consts::FRAC_PI_2,
    time::Duration,
};

mod focus;

use lancenter_net::{PlayerName, Presence};
use macroquad::prelude::*;

pub(crate) use self::focus::State;
use self::focus::{Focus, Keys, Kind, Step};
use crate::{
    scene::{
        Stage,
        palette::{
            self, ACCENT, ACCENT_HOVER, BACKGROUND, FIELD, GOOD, MUTED, PANEL, SHADOW, TEXT,
            WARNING,
        },
    },
    settings::Settings,
    sound::{MAX_VOLUME, Speaker},
};

/// Größe der virtuellen Fläche. Sie wird so in das Fenster eingepasst, dass sie ganz
/// zu sehen ist; an den Rändern bleibt bei anderem Seitenverhältnis Hintergrund.
pub(crate) const SURFACE: Vec2 = Vec2::new(1280.0, 720.0);

/// Größte Rundung der Ecken von Tafeln, Feldern und Schaltflächen.
const CORNER: f32 = 10.0;
/// So viele Stücke hat der Bogen einer Ecke.
const CORNER_STEPS: u16 = 6;
/// Punkte auf dem Umriss einer Fläche mit runden Ecken.
const OUTLINE_POINTS: u16 = 4 * (CORNER_STEPS + 1);
/// Um so viel ragt eine Schaltfläche aus ihrem Sockel, bis man sie drückt.
const BUTTON_RISE: f32 = 3.0;

/// So lange nach der letzten Eingabe oder Bewegung wird jedes Bild gezeichnet.
const ACTIVE_SECONDS: f64 = 1.0;
/// Danach liegt zwischen zwei Bildern diese Pause. Kurz genug, dass niemand sie bemerkt,
/// wenn es weitergeht, und bei 60 Hz sicher vor dem übernächsten Bildwechsel zu Ende: Das
/// ergibt 30 Bilder pro Sekunde. `blocking_event_loop` von miniquad scheidet aus: Unter Windows
/// und X11 weckt es das Fenster nur bei Eingaben, nicht bei Nachrichten aus dem Netz.
const IDLE_PAUSE: Duration = Duration::from_millis(25);

/// So lange wartet eine Rückfrage auf den zweiten Druck.
pub(crate) const CONFIRM_SECONDS: f64 = 3.0;

const FONT: &[u8] = include_bytes!("../../assets/DejaVuSans.ttf");

pub(crate) struct Ui {
    font: Font,
    /// Schriftgröße, für die [`Self::reserve_glyphs`] schon Platz gemacht hat.
    reserved: u16,
    scale: f32,
    offset: Vec2,
    active_until: Cell<f64>,
    focus: RefCell<Focus>,
    stage: RefCell<Stage>,
    speaker: Speaker,
    /// Dreiecke der Fläche, die gerade gezeichnet wird; behält ihren Speicher.
    mesh: RefCell<Mesh>,
    mouse: Vec2,
    /// Wo der Zeiger für ein stummes Spiel steht, siehe [`Self::mute`].
    muted: Cell<Option<Vec2>>,
    /// Eingegebene Zeichen dieses Bildes.
    typed: String,
    /// Wann eine gehaltene Rücktaste das nächste Zeichen löscht.
    next_erase: f64,
    erase: bool,
    /// Beschriftung des Felds, das den Fokus bekommen soll.
    wanted: Cell<Option<&'static str>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Align {
    Left,
    Center,
    Right,
}

impl Ui {
    pub(crate) fn new(settings: &Settings) -> Self {
        let font = load_ttf_font_from_bytes(FONT).expect("mitgelieferte Schrift ist gültig");
        Self {
            font,
            reserved: 0,
            scale: 1.0,
            offset: Vec2::ZERO,
            active_until: Cell::new(0.0),
            focus: RefCell::default(),
            wanted: Cell::new(None),
            stage: RefCell::new(Stage::new(settings.simple_graphics)),
            speaker: Speaker::new(settings.volume),
            mesh: RefCell::new(Mesh { vertices: Vec::new(), indices: Vec::new(), texture: None }),
            mouse: mouse_position().into(),
            muted: Cell::default(),
            typed: String::new(),
            next_erase: 0.0,
            erase: false,
        }
    }

    pub(crate) fn begin_frame(&mut self) {
        let screen = vec2(screen_width(), screen_height());
        self.scale = (screen.x / SURFACE.x).min(screen.y / SURFACE.y).max(0.1);
        self.offset = (screen - SURFACE * self.scale) / 2.0;
        self.reserve_glyphs();
        clear_background(BACKGROUND);
        self.stage.get_mut().tick(self.scale, get_frame_time());
        self.read_keyboard();
    }

    /// Macht Platz für die Schrift, bevor etwas gezeichnet ist. Wüchse ihre Textur erst mitten im
    /// Bild, wäre darin aller Text schwarz, der schon gezeichnet ist. Ein breites, flaches
    /// Zeichen lässt sie wachsen und braucht selbst kaum etwas davon.
    fn reserve_glyphs(&mut self) {
        let size = (700.0 * self.scale).clamp(700.0, 1500.0) as u16;
        if size > self.reserved {
            self.reserved = size;
            self.font.populate_font_cache(&['—'], size);
        }
    }

    /// Etwas bewegt sich, also vorerst jedes Bild zeichnen.
    pub(crate) fn animate(&self) {
        self.active_until.set(get_time() + ACTIVE_SECONDS);
    }

    /// Schont Prozessor und Akku, solange nichts passiert.
    pub(crate) fn end_frame(&self) {
        if self.stage.borrow().is_busy() {
            self.animate();
        }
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
        let tab = tab.then_some(if shift { Step::Previous } else { Step::Next });
        let direction = |keys: [KeyCode; 4]| {
            let steps = [Step::Left, Step::Right, Step::Up, Step::Down];
            keys.into_iter().zip(steps).find_map(|(key, step)| is_key_pressed(key).then_some(step))
        };
        let arrows = [KeyCode::Left, KeyCode::Right, KeyCode::Up, KeyCode::Down];
        let letters = [KeyCode::A, KeyCode::D, KeyCode::W, KeyCode::S];
        let focus = self.focus.get_mut();
        focus.begin(Keys {
            step: tab.or(direction(arrows)),
            letter: direction(letters),
            enter: is_key_pressed(KeyCode::Enter) || is_key_pressed(KeyCode::KpEnter),
            space: is_key_pressed(KeyCode::Space),
            mouse: moved,
        });
        // Esc öffnet und schließt Ansichten; wer es drückt, bedient sie auch mit Tasten.
        if is_key_pressed(KeyCode::Escape) {
            focus.show();
        }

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

    /// Zeichenfläche für die Körper der Spiele. Nicht über das Bild hinaus festhalten.
    pub(crate) fn stage(&self) -> RefMut<'_, Stage> {
        self.stage.borrow_mut()
    }

    pub(crate) fn speaker(&self) -> &Speaker {
        &self.speaker
    }

    /// Nennt die aktuelle Ansicht, damit der Fokus in jeder von vorn beginnt.
    pub(crate) fn scene(&self, name: &'static str) {
        self.focus.borrow_mut().scene(name);
    }

    /// Ob gerade mit der Tastatur bedient wird.
    pub(crate) fn by_keyboard(&self) -> bool {
        self.focus.borrow().is_visible()
    }

    /// Macht alles stumm, was bis [`Self::unmute`] gezeichnet wird: Keine Taste gilt als
    /// gedrückt, kein Element nimmt Fokus oder Klicks an, und der Zeiger ruht an der Stelle
    /// `pointer`. So läuft ein Spiel hinter dem Menü weiter, ohne davon zu wissen. Dafür
    /// fragen Spiele Tasten und Maus nur über [`Ui`] ab.
    pub(crate) fn mute(&self, pointer: Vec2) {
        self.muted.set(Some(pointer));
    }

    pub(crate) fn unmute(&self) {
        self.muted.set(None);
    }

    fn hears(&self) -> bool {
        self.muted.get().is_none()
    }

    pub(crate) fn key_pressed(&self, key: KeyCode) -> bool {
        self.hears() && is_key_pressed(key)
    }

    pub(crate) fn key_down(&self, key: KeyCode) -> bool {
        self.hears() && is_key_down(key)
    }

    pub(crate) fn mouse_pressed(&self, button: MouseButton) -> bool {
        self.hears() && is_mouse_button_pressed(button)
    }

    pub(crate) fn mouse_down(&self, button: MouseButton) -> bool {
        self.hears() && is_mouse_button_down(button)
    }

    /// Wie weit das Mausrad gedreht wurde.
    pub(crate) fn wheel(&self) -> f32 {
        if self.hears() { mouse_wheel().1 } else { 0.0 }
    }

    /// Meldet ein Element an, es sei denn, es ist gerade stumm.
    fn add(&self, label: &str, area: Rect, kind: Kind) -> State {
        if self.hears() {
            self.focus.borrow_mut().add(label, area, kind)
        } else {
            State { focused: false, activated: false, change: 0 }
        }
    }

    /// Meldet eine Spielfläche an, die Pfeiltasten und Eingabetaste bekommt.
    pub(crate) fn canvas(&self, label: &str, area: Rect) -> State {
        self.add(label, area, Kind::Canvas)
    }

    /// Meldet die Spielfläche eines Echtzeitspiels an. Sie bekommt die Pfeiltasten und
    /// behält die Leertaste für sich, egal wo der Fokus steht.
    pub(crate) fn arcade(&self, label: &str, area: Rect) {
        self.add(label, area, Kind::Arcade);
    }

    /// Meldet ein Element an. Liefert, ob es hervorgehoben ist und ob es
    /// angeklickt oder mit der Tastatur ausgelöst wurde.
    fn interact(&self, label: &str, area: Rect) -> (bool, bool) {
        let (state, clicked) = self.offer(label, area, Kind::Button);
        if self.by_keyboard() {
            (state.focused, state.activated)
        } else {
            (self.hovered(area), clicked)
        }
    }

    /// Meldet ein Element an und rahmt es ein, wenn die Tastatur darauf steht. Liefert dazu,
    /// ob es angeklickt wurde.
    fn offer(&self, label: &str, area: Rect, kind: Kind) -> (State, bool) {
        let state = self.add(label, area, kind);
        let clicked = self.clicked(area);
        if clicked {
            self.focus.borrow_mut().select_last();
        }
        if self.by_keyboard() && state.focused {
            let frame = Rect::new(area.x - 4.0, area.y - 4.0, area.w + 8.0, area.h + 8.0);
            self.outline(frame, TEXT);
        }
        (state, clicked)
    }

    /// Fläche mit runden Ecken und einem Hauch von Wölbung.
    pub(crate) fn panel(&self, area: Rect, color: Color) {
        self.fill(area, corner(area), [palette::shade(color, 1.07), palette::shade(color, 0.95)]);
    }

    /// Tafel, die Zusammengehöriges trägt. Sie hebt sich mit einem weichen Schatten
    /// und einer hellen Kante vom Hintergrund ab.
    pub(crate) fn card(&self, area: Rect) {
        let radius = corner(area);
        self.halo(area.offset(vec2(0.0, 5.0)), radius, 16.0, palette::with_alpha(SHADOW, 0.34));
        self.panel(area, PANEL);
        self.stroke(area, radius, 1.0, palette::with_alpha(TEXT, 0.055));
    }

    /// Dunkelt alles bisher Gezeichnete im ganzen Fenster ab.
    pub(crate) fn dim() {
        // Das ganze Fenster, auch die Ränder neben der virtuellen Fläche. Ein schlichtes
        // Rechteck: Die Fläche mit weichem Rand zeigte hier ihre Nähte.
        let veil = palette::with_alpha(SHADOW, 0.62);
        draw_rectangle(0.0, 0.0, screen_width(), screen_height(), veil);
    }

    pub(crate) fn outline(&self, area: Rect, color: Color) {
        self.stroke(area, corner(area), 2.0, color);
    }

    /// Kleiner Punkt vor einem Listeneintrag.
    pub(crate) fn dot(&self, center: Vec2, color: Color) {
        const RADIUS: f32 = 5.0;
        let area = Rect::new(center.x - RADIUS, center.y - RADIUS, 2.0 * RADIUS, 2.0 * RADIUS);
        self.fill(area, RADIUS, [color, color]);
    }

    /// Kreis mit beliebigem Halbmesser.
    pub(crate) fn spot(&self, center: Vec2, radius: f32, color: Color) {
        let area = Rect::new(center.x - radius, center.y - radius, 2.0 * radius, 2.0 * radius);
        self.fill(area, radius, [color, color]);
    }

    /// Gerader Strich, etwa für eine Karte.
    pub(crate) fn line(&self, from: Vec2, to: Vec2, width: f32, color: Color) {
        let corner = |at: Vec2| self.to_screen(Rect::new(at.x, at.y, 0.0, 0.0)).point();
        let (from, to) = (corner(from), corner(to));
        draw_line(from.x, from.y, to.x, to.y, width * self.scale, color);
    }

    /// Füllt eine Fläche mit runden Ecken, oben in der ersten und unten in der zweiten
    /// Farbe. Der Rand läuft über einen Bildpunkt aus, damit er auch ohne
    /// Kantenglättung des Fensters nicht stufig wirkt.
    fn fill(&self, area: Rect, radius: f32, [top, bottom]: [Color; 2]) {
        let rect = self.to_screen(area);
        let tone = |point: Vec2| palette::mix(top, bottom, (point.y - rect.y) / rect.h.max(1.0));
        let mut mesh = self.mesh.borrow_mut();
        mesh.vertices.clear();
        mesh.indices.clear();
        mesh.vertices.push(vertex(rect.center(), palette::mix(top, bottom, 0.5)));
        let points = || outline(rect, radius * self.scale);
        mesh.vertices.extend(points().map(|(point, out)| vertex(point - out * 0.5, tone(point))));
        mesh.vertices.extend(
            points().map(|(point, out)| {
                vertex(point + out * 0.5, palette::with_alpha(tone(point), 0.0))
            }),
        );
        for point in 0..OUTLINE_POINTS {
            let next = (point + 1) % OUTLINE_POINTS;
            mesh.indices.extend([0, 1 + point, 1 + next]);
        }
        bridge(&mut mesh.indices, 1, 1 + OUTLINE_POINTS);
        draw_mesh(&mesh);
    }

    /// Linie der Breite `width` innen entlang des Rands einer Fläche mit runden Ecken.
    fn stroke(&self, area: Rect, radius: f32, width: f32, color: Color) {
        let rect = self.to_screen(area);
        let (radius, width) = (radius * self.scale, (width * self.scale).max(1.0));
        let inner = Rect::new(
            rect.x + width,
            rect.y + width,
            (rect.w - 2.0 * width).max(0.0),
            (rect.h - 2.0 * width).max(0.0),
        );
        let clear = palette::with_alpha(color, 0.0);
        let mut mesh = self.mesh.borrow_mut();
        mesh.vertices.clear();
        mesh.indices.clear();
        // Von außen nach innen: durchsichtig, Farbe, Farbe, durchsichtig.
        let rings = [(rect, radius, 0.5, clear), (rect, radius, -0.5, color)]
            .into_iter()
            .chain([(inner, radius - width, 0.5, color), (inner, radius - width, -0.5, clear)]);
        for (ring, (rect, radius, shift, color)) in (0u16..).zip(rings) {
            let points = outline(rect, radius.max(0.0));
            mesh.vertices.extend(points.map(|(point, out)| vertex(point + out * shift, color)));
            if ring > 0 {
                bridge(&mut mesh.indices, (ring - 1) * OUTLINE_POINTS, ring * OUTLINE_POINTS);
            }
        }
        draw_mesh(&mesh);
    }

    /// Weicher Schein um eine Fläche mit runden Ecken, der nach `spread` verklungen ist.
    fn halo(&self, area: Rect, radius: f32, spread: f32, color: Color) {
        let rect = self.to_screen(area);
        let mut mesh = self.mesh.borrow_mut();
        mesh.vertices.clear();
        mesh.indices.clear();
        mesh.vertices.push(vertex(rect.center(), color));
        let points = || outline(rect, radius * self.scale);
        mesh.vertices.extend(points().map(|(point, _)| vertex(point, color)));
        mesh.vertices.extend(points().map(|(point, out)| {
            vertex(point + out * spread * self.scale, palette::with_alpha(color, 0.0))
        }));
        for point in 0..OUTLINE_POINTS {
            let next = (point + 1) % OUTLINE_POINTS;
            mesh.indices.extend([0, 1 + point, 1 + next]);
        }
        bridge(&mut mesh.indices, 1, 1 + OUTLINE_POINTS);
        draw_mesh(&mesh);
    }

    pub(crate) fn clicked(&self, area: Rect) -> bool {
        self.hovered(area) && self.mouse_pressed(MouseButton::Left)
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

    /// Zeile mit einer Lautstärke von 0 bis [`MAX_VOLUME`]. Sie ist ein einziges Element: Mit
    /// der Tastatur ändern ← und → den Wert, die Maus trifft „−“, „+“ oder eine Stufe.
    pub(crate) fn volume(&self, area: Rect, label: &str, size: f32, value: &mut u8) {
        const STEP: f32 = 12.0;
        const SIGN: f32 = 20.0;
        /// Breite von „−“ bis zur Prozentzahl.
        const WIDTH: f32 = 2.0 * SIGN + STEP * MAX_VOLUME as f32 + 60.0;
        let (state, _) = self.offer(label, area, Kind::Value);
        let mut change = state.change;
        let (base, right) = self.row(area, label, size);
        let mut left = right - WIDTH;
        let sign = |text, x| {
            let area = Rect::new(x, area.y, SIGN, area.h);
            let color = if self.hovered(area) { TEXT } else { MUTED };
            self.text(text, area.center().x, base + 1.0, 18.0, color, Align::Center);
            self.clicked(area)
        };
        if sign("−", left) {
            change = -1;
        }
        left += SIGN + 6.0;
        for level in 1..=MAX_VOLUME {
            // Nur ein Klick zählt: Eine gehaltene Maustaste gleitet auch von anderswo hierher.
            if self.clicked(Rect::new(left, area.y, STEP, area.h)) {
                *value = level;
            }
            let height = 4.0 + f32::from(level);
            let mark = Rect::new(left + 2.0, base - height, STEP - 4.0, height);
            let empty = palette::shade(FIELD, 1.35);
            self.panel(mark, if level <= *value { ACCENT } else { empty });
            left += STEP;
        }
        if sign("+", left + 6.0) {
            change = 1;
        }
        *value = value.saturating_add_signed(change).min(MAX_VOLUME);
        let label = match *value {
            0 => "aus".into(),
            level => format!("{} %", u16::from(level) * 100 / u16::from(MAX_VOLUME)),
        };
        self.text(&label, right, base, 14.0, MUTED, Align::Right);
    }

    /// Zeile mit einer Einstellung, die zwischen zwei Werten wechselt; `shown` nennt den
    /// jetzigen. Liefert, ob zu wechseln ist.
    pub(crate) fn toggle(&self, area: Rect, label: &str, size: f32, shown: &str) -> bool {
        let (state, clicked) = self.offer(label, area, Kind::Value);
        let (base, right) = self.row(area, label, size);
        let color = if self.hovered(area) { TEXT } else { MUTED };
        self.text(&format!("◀  {shown}  ▶"), right, base, 14.0, color, Align::Right);
        clicked || state.activated || state.change != 0
    }

    /// Hintergrund und Beschriftung einer Einstellung. Liefert Grundlinie und rechten Rand für
    /// ihren Wert.
    fn row(&self, area: Rect, label: &str, size: f32) -> (f32, f32) {
        const PADDING: f32 = 14.0;
        self.panel(area, FIELD);
        let base = area.center().y + size * 0.36;
        self.text(label, area.x + PADDING, base, size, TEXT, Align::Left);
        (base, area.right() - PADDING)
    }

    /// Fortschrittsbalken ohne Beschriftung.
    pub(crate) fn bar(&self, area: Rect, done: u64, total: u64) {
        let fraction = if total == 0 { 0.0 } else { (done as f64 / total as f64) as f32 };
        let radius = corner(area);
        self.fill(area, radius, [palette::shade(FIELD, 0.85), FIELD]);
        // Schmaler als hoch wäre der Balken keine runde Form mehr.
        let width = (area.w * fraction.clamp(0.0, 1.0)).max(area.h);
        if fraction > 0.0 {
            self.fill(Rect { w: width, ..area }, radius, [palette::shade(GOOD, 1.1), GOOD]);
        }
    }

    pub(crate) fn progress(&self, area: Rect, done: u64, total: u64) {
        self.bar(area, done, total);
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

    /// Zentrierter Text mit dunklem Saum, damit er vor jedem Hintergrund lesbar bleibt.
    pub(crate) fn outlined_text(&self, text: &str, at: Vec2, size: f32, color: Color) {
        let dark = palette::with_alpha(palette::SHADOW, 0.75 * color.a);
        for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, 1.5)] {
            self.text(text, at.x + dx, at.y + dy, size, dark, Align::Center);
        }
        self.text(text, at.x, at.y, size, color, Align::Center);
    }

    /// Breite eines einzeiligen Textes.
    pub(crate) fn width(&self, text: &str, size: f32) -> f32 {
        self.text_width(text, size) / self.scale
    }

    /// Kürzt einen Text mit „…“, bis er in die Breite passt.
    pub(crate) fn shortened(&self, text: &str, width: f32, size: f32) -> String {
        let fits = |text: &str| self.text_width(text, size) <= width * self.scale;
        let mut text = text.to_owned();
        if fits(&text) {
            return text;
        }
        while text.pop().is_some() {
            let candidate = format!("{}…", text.trim_end());
            if fits(&candidate) {
                return candidate;
            }
        }
        text
    }

    pub(crate) fn button(&self, area: Rect, label: &str, enabled: bool) -> bool {
        let (highlighted, pressed) =
            if enabled { self.interact(label, area) } else { (false, false) };
        let radius = corner(area);
        let held = enabled && self.hovered(area) && is_mouse_button_down(MouseButton::Left);
        // Die Schaltfläche steht auf einem dunkleren Sockel und sinkt beim Drücken hinein.
        let sink = if held { BUTTON_RISE - 1.0 } else { 0.0 };
        let face = Rect::new(area.x, area.y + sink, area.w, area.h - BUTTON_RISE);
        let color = if !enabled {
            FIELD
        } else if highlighted {
            ACCENT_HOVER
        } else {
            ACCENT
        };
        let base = Rect::new(area.x, area.y + BUTTON_RISE, area.w, area.h - BUTTON_RISE);
        self.fill(base, radius, [palette::shade(color, 0.62); 2]);
        self.fill(face, radius, [palette::shade(color, 1.08), palette::shade(color, 0.92)]);
        if enabled {
            self.stroke(face, radius, 1.0, palette::with_alpha(TEXT, 0.14));
        }
        self.text(
            label,
            area.x + area.w / 2.0,
            face.y + face.h / 2.0 + 7.0,
            20.0,
            if enabled { TEXT } else { MUTED },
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
        if *value {
            self.panel(square, GOOD);
            // Haken aus zwei Strichen.
            let point = |dx: f32, dy: f32| self.offset + vec2(x + dx, y + dy) * self.scale;
            let [start, bend, end] = [point(5.5, 11.5), point(9.5, 15.5), point(16.5, 7.0)];
            let thickness = 2.6 * self.scale;
            draw_line(start.x, start.y, bend.x, bend.y, thickness, BACKGROUND);
            draw_line(bend.x, bend.y, end.x, end.y, thickness, BACKGROUND);
        } else {
            self.panel(square, palette::shade(FIELD, 1.25));
            self.stroke(square, corner(square), 1.0, palette::with_alpha(TEXT, 0.2));
        }
        if highlighted {
            self.outline(square, ACCENT_HOVER);
        }
        self.text(label, x + SIZE + 12.0, y + 17.0, 17.0, TEXT, Align::Left);
    }

    /// Text, den man anklicken kann, um ihn zu ändern. Mit derselben Beschriftung wie das
    /// [`Self::text_field`], das ihn dann ersetzt, behält dieses den Fokus.
    pub(crate) fn editable(&self, area: Rect, label: &str, shown: &str, size: f32) -> bool {
        let (highlighted, pressed) = self.interact(label, area);
        if highlighted {
            self.panel(area, FIELD);
        }
        let baseline = area.y + area.h / 2.0 + size * 0.36;
        self.text(shown, area.x + 14.0, baseline, size, TEXT, Align::Left);
        pressed
    }

    /// Das [`Self::text_field`] mit dieser Beschriftung bekommt den Fokus, sobald es erscheint.
    pub(crate) fn focus_field(&self, label: &'static str) {
        self.wanted.set(Some(label));
    }

    /// Eingabefeld mit Schaltfläche daneben. Liefert `true`, wenn die Eingabe gilt, und
    /// `false`, wenn sie mit Esc verworfen wurde.
    pub(crate) fn prompt(
        &self,
        (field, label): (Rect, &str),
        (button, action): (Rect, &str),
        value: &mut String,
        max_chars: usize,
    ) -> Option<bool> {
        self.text_field(field, label, value, max_chars);
        let done = self.button(button, action, true)
            || self.key_pressed(KeyCode::Enter)
            || self.key_pressed(KeyCode::KpEnter);
        (done || self.key_pressed(KeyCode::Escape)).then_some(done)
    }

    /// Leeres Feld, das nur auf Einfügen wartet. Ein Klick genügt dafür; Strg+V fragt der
    /// Aufrufer selbst ab, denn es gilt auch ohne Fokus. `problem` steht anstelle der
    /// Beschriftung im Feld.
    pub(crate) fn paste_field(&self, area: Rect, label: &str, problem: Option<&str>) -> bool {
        let (highlighted, pressed) = self.interact(label, area);
        self.fill(area, corner(area), [palette::shade(FIELD, 0.82), FIELD]);
        let (border, color) = match problem {
            Some(_) => (WARNING, WARNING),
            None if highlighted => (ACCENT, TEXT),
            None => (MUTED, MUTED),
        };
        self.outline(area, border);
        let baseline = area.y + area.h / 2.0 + 6.0;
        self.text(problem.unwrap_or(label), area.x + 14.0, baseline, 18.0, color, Align::Left);
        let keys = if cfg!(target_os = "macos") { "Cmd+V" } else { "Strg+V" };
        self.text(keys, area.right() - 14.0, baseline, 15.0, MUTED, Align::Right);
        pressed
    }

    /// Eingabefeld für einen Namen aus höchstens `max_chars` Zeichen.
    pub(crate) fn text_field(&self, area: Rect, label: &str, value: &mut String, max_chars: usize) {
        let mut state = self.add(label, area, Kind::Field);
        let wanted = self.wanted.get() == Some(label);
        if wanted {
            self.wanted.set(None);
        }
        if wanted || self.clicked(area) {
            self.focus.borrow_mut().select_last();
            state.focused = true;
        }
        // Oben dunkler: Das Feld wirkt eingelassen statt aufgesetzt.
        self.fill(area, corner(area), [palette::shade(FIELD, 0.82), FIELD]);
        let mut cursor = "";
        if state.focused {
            for c in self.typed.chars().filter(|&c| PlayerName::is_allowed(c)) {
                if value.chars().count() < max_chars {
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
        self.muted.get().unwrap_or((self.mouse - self.offset) / self.scale)
    }

    pub(crate) fn hovered(&self, area: Rect) -> bool {
        self.hears() && self.to_screen(area).contains(mouse_position().into())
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

/// Rundung der Ecken einer Fläche: bei kleinen Flächen entsprechend weniger.
fn corner(area: Rect) -> f32 {
    (area.w.min(area.h) * 0.3).min(CORNER)
}

fn vertex(point: Vec2, color: Color) -> Vertex {
    Vertex::new2(point.extend(0.0), Vec2::ZERO, color)
}

/// Punkte auf dem Umriss einer Fläche mit runden Ecken, einmal herum, jeweils mit
/// der Richtung nach außen. Es sind immer [`OUTLINE_POINTS`] Punkte.
fn outline(rect: Rect, radius: f32) -> impl Iterator<Item = (Vec2, Vec2)> {
    let radius = radius.min(rect.w / 2.0).min(rect.h / 2.0).max(0.0);
    // Mittelpunkte der Eckbögen: links oben, rechts oben, rechts unten, links unten.
    let centers = [
        vec2(rect.x + radius, rect.y + radius),
        vec2(rect.right() - radius, rect.y + radius),
        vec2(rect.right() - radius, rect.bottom() - radius),
        vec2(rect.x + radius, rect.bottom() - radius),
    ];
    (0u16..).zip(centers).flat_map(move |(quarter, center)| {
        (0..=CORNER_STEPS).map(move |step| {
            let turn = f32::from(quarter + 2) + f32::from(step) / f32::from(CORNER_STEPS);
            let out = Vec2::from_angle(turn * FRAC_PI_2);
            (center + out * radius, out)
        })
    })
}

/// Verbindet zwei Umrisse, die bei `inner` und `outer` beginnen, zu einem Band.
fn bridge(indices: &mut Vec<u16>, inner: u16, outer: u16) {
    for point in 0..OUTLINE_POINTS {
        let next = (point + 1) % OUTLINE_POINTS;
        indices.extend([inner + point, outer + point, outer + next]);
        indices.extend([inner + point, outer + next, inner + next]);
    }
}

/// Ob gedrückt ist, womit sich Elemente auslösen lassen, auch solange [`Ui::mute`] gilt.
pub(crate) fn is_confirming() -> bool {
    is_mouse_button_down(MouseButton::Left)
        || [KeyCode::Enter, KeyCode::KpEnter, KeyCode::Space].into_iter().any(is_key_down)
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
                (format!("Hilfsserver · {ping} ms"), WARNING)
            } else {
                (format!("direkt · {ping} ms"), GOOD)
            }
        }
        Presence::Interrupted => ("unterbrochen".into(), WARNING),
        Presence::Offline => ("offline".into(), MUTED),
        Presence::OtherVersion(version) => (format!("Version {version}"), WARNING),
    }
}
