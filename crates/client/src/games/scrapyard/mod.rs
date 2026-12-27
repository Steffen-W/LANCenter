//! Schrottwache: Ablauf eines Bildes und Steuerung des eigenen Wachroboters.
//!
//! - [`layout`]: Kamera und Umrechnung zwischen Kacheln und Welt
//! - [`render`]: Hof, Roboter und alles, was darauf steht, als Körper
//! - [`machines`]: Körper der Maschinen
//! - [`effects`]: Schüsse, Explosionen und Trümmer aus den Ereignissen
//! - [`hud`]: Tafeln und Texte darüber
//! - [`records`]: Bestenliste dieses Rechners

mod effects;
mod hud;
mod layout;
mod machines;
mod records;
mod render;

use lancenter_net::{Group, GroupView, MatchId, MatchInfo, MatchKey};
use lancenter_scrapyard::{
    Action, Input, Interpolator, MAX_CARDS, Phase, PlayerId, PlayerState, Position, Predictor,
    TICK_SECONDS, Weapon,
};
use macroquad::prelude::*;

use self::{
    effects::{Effects, Viewer},
    hud::Table,
    records::{Record, Records},
    render::{Scenery, Shot},
};
use crate::{
    games::realtime::Pace,
    scene::Stage,
    sound::{Sound, Speaker},
    ui::Ui,
};

/// So viele Schritte lang wird nach einem Druck auf E oder die rechte Maustaste versucht
/// zu setzen. Kürzer als die Pause der Setz-Waffen, sonst stünde alles doppelt da.
const PLACE_STEPS: u8 = 6;

/// Zifferntasten für die Waffen, in der Pause die ersten davon für die Karten.
const DIGITS: [KeyCode; Weapon::ALL.len()] = [
    KeyCode::Key1,
    KeyCode::Key2,
    KeyCode::Key3,
    KeyCode::Key4,
    KeyCode::Key5,
    KeyCode::Key6,
    KeyCode::Key7,
];
/// Pfeiltasten für links, rechts, oben und unten: Sie zielen und feuern zugleich.
const ARROWS: [KeyCode; 4] = [KeyCode::Left, KeyCode::Right, KeyCode::Up, KeyCode::Down];
/// Erst wenn sich der Zeiger so weit bewegt, zielt nach den Pfeiltasten wieder die Maus.
const POINTER_SLACK: f32 = 6.0;

/// Welche Waffe der Spieler in der Hand haben will.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Belt {
    selected: Weapon,
    /// Zuletzt gewählte Waffe zum Hinstellen, siehe [`Self::placing`].
    gadget: Option<Weapon>,
}

impl Default for Belt {
    fn default() -> Self {
        Self { selected: Weapon::Riveter, gadget: None }
    }
}

impl Belt {
    fn select(&mut self, weapon: Weapon, unlocked: Weapon) {
        if weapon <= unlocked {
            self.selected = weapon;
            if weapon.places_prop() {
                self.gadget = Some(weapon);
            }
        }
    }

    /// Eine Waffe weiter oder zurück, im Kreis durch die freigeschalteten.
    fn cycle(&mut self, forward: bool, unlocked: Weapon) {
        let free = Weapon::ALL.into_iter().filter(|&weapon| weapon <= unlocked);
        let next = if forward {
            free.clone().find(|&weapon| weapon > self.selected).or(free.clone().min())
        } else {
            free.clone().rfind(|&weapon| weapon < self.selected).or(free.max())
        };
        if let Some(next) = next {
            self.select(next, unlocked);
        }
    }

    /// Was E und die rechte Maustaste setzen, wenn man kein Geschütz trägt. Ohne eigene Wahl
    /// das zuletzt Freigeschaltete.
    fn placing(self, unlocked: Weapon) -> Option<Weapon> {
        self.gadget.filter(|&gadget| gadget <= unlocked).or_else(|| {
            let mut all = Weapon::ALL.into_iter();
            all.rfind(|&weapon| weapon.places_prop() && weapon <= unlocked)
        })
    }

    /// Legt weg, was nicht mehr frei (neue Runde) oder leer ist.
    fn check(&mut self, mine: &PlayerState) {
        let empty =
            mine.weapon == self.selected && mine.ammo == 0 && self.selected.capacity().is_some();
        if self.selected > mine.unlocked || empty {
            self.selected = Weapon::Riveter;
        }
    }
}

pub(crate) struct Scrapyard {
    id: MatchId,
    predictor: Predictor,
    /// Runde, zu der die Vorhersage gehört.
    round: u16,
    interpolator: Interpolator,
    pace: Pace,
    belt: Belt,
    /// Blickrichtung im Bogenmaß wie in der Simulation.
    aim: f32,
    /// Wo der Mauszeiger zuletzt war, solange die Pfeiltasten zielen. `None`, wenn die
    /// Maus zielt.
    resting_pointer: Option<Vec2>,
    /// Die linke Maustaste wird gehalten, seit sie im Feld gedrückt wurde.
    trigger: bool,
    /// Eine Feuertaste wurde seit dem letzten Schritt gedrückt, vielleicht nur kurz.
    fire: bool,
    /// Verbleibende Schritte, in denen gesetzt werden soll.
    placing: u8,
    /// Eine Granate soll fliegen.
    throw: bool,
    /// Gewählte Karte, bis sie verschickt ist.
    choice: Option<u8>,
    /// Wann das eigene Mündungsfeuer frühestens wieder aufblitzt.
    next_muzzle: f64,
    effects: Effects,
    scenery: Scenery,
    records: Records,
}

impl Scrapyard {
    pub(crate) fn new(id: MatchId) -> Self {
        Self {
            id,
            predictor: Predictor::default(),
            round: 0,
            interpolator: Interpolator::default(),
            pace: Pace::new(),
            belt: Belt::default(),
            aim: 0.0,
            resting_pointer: None,
            trigger: false,
            fire: false,
            placing: 0,
            throw: false,
            choice: None,
            next_muzzle: 0.0,
            effects: Effects::default(),
            scenery: Scenery::default(),
            records: Records::default(),
        }
    }

    pub(crate) fn id(&self) -> MatchId {
        self.id
    }

    pub(crate) fn frame(
        &mut self,
        ui: &Ui,
        group: &mut Group,
        view: &GroupView,
        (key, info): (MatchKey, &MatchInfo),
    ) {
        ui.animate();
        let me = info.seat(view.me).map(|seat| seat.id);
        let mut stage = ui.stage();
        stage.begin(&layout::VIEW);
        // Pfeiltasten und Leertaste steuern hier den Roboter und nicht den Fokus.
        ui.arcade("Schrottwache", layout::field_area(&stage));
        self.read_controls(ui, &stage, me);
        self.simulate(ui, group, me);
        self.record(info, me);

        let world = self.interpolator.state();
        if let Some(world) = world {
            let players = self.interpolator.players();
            let enemies = self.interpolator.enemies();
            let sparks = self.interpolator.sparks();
            // Beim Wechsel der Runde stünde die eigene Figur sonst schon am Start, während das
            // alte Feld noch zu sehen ist.
            let own =
                self.predictor.position(self.pace.alpha()).filter(|_| world.round == self.round);
            let seconds = get_frame_time();
            let near = own.map(layout::ground);
            let place = |id| {
                if Some(id) == me && near.is_some() {
                    return near;
                }
                let player = players.iter().find(|player| player.id == id)?;
                Some(layout::ground(player.position))
            };
            let viewer = Viewer { speaker: ui.speaker(), me, near };
            self.effects.observe(&mut stage, world, viewer, place, seconds);
            let shot = Shot {
                state: world,
                players: &players,
                enemies: &enemies,
                sparks: &sparks,
                me,
                own: own.map(|position| (position, self.aim)),
                effects: &self.effects,
                seconds,
                time: get_time(),
            };
            self.scenery.draw(&mut stage, &shot);
        }
        stage.end();

        let table = Table { view, key, info, state: world, me, selected: self.belt.selected };
        hud::labels(ui, &stage, &table, &self.scenery, &self.effects);
        drop(stage);
        hud::sidebar(ui, &table);
        hud::notice(ui, &table, &self.records, self.pace.is_stalled());
        let choice = hud::cards(ui, &table);
        self.choice = self.choice.or(choice);
    }

    /// Trägt eine verlorene Runde, an der man teilnahm, in die Bestenliste ein.
    fn record(&mut self, info: &MatchInfo, me: Option<PlayerId>) {
        let Some(world) = self.interpolator.state() else { return };
        let over = matches!(world.phase, Phase::Over { .. });
        if over && self.records.pending {
            let names: Vec<_> = info.players.iter().map(|seat| seat.name.as_str()).collect();
            let (wave, score) = (world.wave, hud::total_score(world));
            self.records.add(Record { wave, score, crew: names.join(", ") });
        }
        self.records.pending = !over && me.is_some();
    }

    fn mine(&self, me: Option<PlayerId>) -> Option<PlayerState> {
        self.interpolator.state()?.player(me?).copied()
    }

    /// Merkt sich, was Tastatur und Maus in diesem Bild verlangen. Zuschauer steuern nichts.
    fn read_controls(&mut self, ui: &Ui, stage: &Stage, me: Option<PlayerId>) {
        let Some(mine) = self.mine(me) else { return };
        let choosing =
            self.interpolator.state().is_some_and(|state| !state.offer(mine.id).is_empty());
        let pointer = ui.pointer();
        let clicked =
            |button| ui.mouse_pressed(button) && layout::field_area(stage).contains(pointer);
        let (pulled, placed) = (clicked(MouseButton::Left), clicked(MouseButton::Right));
        self.trigger = pulled || (self.trigger && ui.mouse_down(MouseButton::Left));
        let selected = self.belt.selected;
        self.belt.check(&mine);
        for (index, (key, weapon)) in DIGITS.into_iter().zip(Weapon::ALL).enumerate() {
            if !ui.key_pressed(key) {
                continue;
            }
            if choosing && index < MAX_CARDS {
                self.choice = Some(index as u8);
            } else {
                self.belt.select(weapon, mine.unlocked);
            }
        }
        let wheel = ui.wheel();
        if wheel != 0.0 {
            self.belt.cycle(wheel < 0.0, mine.unlocked);
        }
        if self.belt.selected != selected {
            ui.speaker().play(Sound::WeaponSwitched, 1.0);
        }
        if let Some(angle) = arrows(ui) {
            self.aim = angle;
            self.resting_pointer = Some(pointer);
        } else if self.resting_pointer.is_some_and(|rest| rest.distance(pointer) > POINTER_SLACK)
            || pulled
            || placed
        {
            self.resting_pointer = None;
        }
        let own = self.predictor.position(self.pace.alpha());
        if self.resting_pointer.is_none()
            && let (Some(own), Some(point)) = (own, stage.pick_ground(pointer))
        {
            self.aim = towards(own, layout::position(point)).unwrap_or(self.aim);
        }
        if !mine.alive() {
            // Was jetzt gedrückt wird, soll nach der Rückkehr nichts mehr auslösen.
            (self.fire, self.placing, self.throw) = (false, 0, false);
            return;
        }
        self.fire |= self.trigger
            || ui.key_down(KeyCode::Space)
            || ui.key_pressed(KeyCode::Space)
            || ARROWS.into_iter().any(|key| ui.key_down(key) || ui.key_pressed(key));
        if placed || ui.key_pressed(KeyCode::E) {
            self.placing = PLACE_STEPS;
        }
        self.throw |= ui.key_pressed(KeyCode::Q);
        self.flash(&mine, ui.speaker());
    }

    /// Zeigt das eigene Mündungsfeuer, ohne auf den ausrichtenden Rechner zu warten.
    fn flash(&mut self, mine: &PlayerState, speaker: &Speaker) {
        let weapon = self.belt.selected;
        let loaded = weapon != mine.weapon || weapon.capacity().is_none() || mine.ammo > 0;
        if self.fire && loaded && !weapon.places_prop() {
            let now = get_time();
            if now >= self.next_muzzle {
                let pause = mine.upgrades.pause_ticks(weapon.pause_ticks());
                self.next_muzzle = now + f64::from(f32::from(pause) * TICK_SECONDS);
                self.effects.shoot(mine.id, weapon, speaker);
            }
        }
    }

    fn simulate(&mut self, ui: &Ui, group: &mut Group, me: Option<PlayerId>) {
        while let Some((id, snapshot)) = group.poll_scrapyard_snapshot() {
            // Verspätete Zustände würden die Vorhersage zurückwerfen.
            if id != self.id || !self.interpolator.push(&snapshot) {
                continue;
            }
            self.pace.hear();
            if let Some(me) = me {
                self.round = snapshot.state.round;
                self.predictor.reconcile(me, &snapshot);
            }
        }

        let elapsed = get_frame_time();
        let mut sent = false;
        for alpha in self.pace.steps(elapsed, TICK_SECONDS) {
            if me.is_some() {
                let input = self.read_input(ui, me);
                let packet = self.predictor.advance(input, alpha);
                group.send_scrapyard_input(self.id, packet);
            }
            sent = true;
        }
        // Ein Druck zwischen zwei Schritten bleibt gemerkt, bis er verschickt ist.
        self.fire &= !sent;
        self.interpolator.advance(elapsed);
    }

    fn read_input(&mut self, ui: &Ui, me: Option<PlayerId>) -> Input {
        let keys = [KeyCode::A, KeyCode::D, KeyCode::W, KeyCode::S];
        let (x, y) = axes(keys.map(|key| ui.key_down(key)));
        let input = Input::towards(x, y).aiming(self.aim);
        if let Some(card) = self.choice.take() {
            return input.holding(self.belt.selected).acting(Action::Choose(card));
        }
        if std::mem::take(&mut self.throw) {
            return input.holding(self.belt.selected).acting(Action::Throw);
        }
        if self.placing > 0 {
            self.placing -= 1;
            let unlocked = self.mine(me).map_or(Weapon::Riveter, |mine| mine.unlocked);
            let gadget = self.belt.placing(unlocked).unwrap_or(self.belt.selected);
            return input.holding(gadget).acting(Action::Place);
        }
        let action = if self.fire { Action::Fire } else { Action::Idle };
        input.holding(self.belt.selected).acting(action)
    }
}

/// Richtung der gehaltenen Pfeiltasten im Bogenmaß wie in der Simulation.
fn arrows(ui: &Ui) -> Option<f32> {
    let (x, y) = axes(ARROWS.map(|key| ui.key_down(key)));
    (x != 0.0 || y != 0.0).then(|| y.atan2(x))
}

/// Richtung aus gehaltenen Tasten für links, rechts, oben und unten.
fn axes([left, right, up, down]: [bool; 4]) -> (f32, f32) {
    let axis = |low, high| f32::from(i8::from(high) - i8::from(low));
    (axis(left, right), axis(up, down))
}

/// Winkel von einer Stelle zur anderen; `None`, wenn sie praktisch zusammenfallen.
fn towards(from: Position, to: Position) -> Option<f32> {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    (dx.hypot(dy) > 0.05).then(|| dy.atan2(dx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unlocked_weapons_can_be_chosen() {
        let mut belt = Belt::default();
        belt.select(Weapon::Launcher, Weapon::Scatter);
        assert_eq!(belt.selected, Weapon::Riveter);
        belt.cycle(false, Weapon::Scatter);
        assert_eq!(belt.selected, Weapon::Scatter, "rückwärts im Kreis");
        belt.cycle(true, Weapon::Scatter);
        assert_eq!(belt.selected, Weapon::Riveter, "vorwärts im Kreis");
        belt.cycle(true, Weapon::Riveter);
        assert_eq!(belt.selected, Weapon::Riveter);
    }

    #[test]
    fn the_right_button_places_the_last_chosen_gadget() {
        let mut belt = Belt::default();
        assert_eq!(belt.placing(Weapon::Scatter), None);
        assert_eq!(belt.placing(Weapon::Launcher), Some(Weapon::Mine));
        belt.select(Weapon::Barrel, Weapon::Launcher);
        belt.select(Weapon::Scatter, Weapon::Launcher);
        assert_eq!(
            (belt.selected, belt.placing(Weapon::Launcher)),
            (Weapon::Scatter, Some(Weapon::Barrel))
        );
        assert_eq!(belt.placing(Weapon::Scatter), None, "neue Runde");
    }

    #[test]
    fn keys_give_eight_directions_and_opposites_cancel() {
        assert_eq!(axes([false, true, false, false]), (1.0, 0.0));
        assert_eq!(axes([true, false, false, true]), (-1.0, 1.0));
        assert_eq!(axes([true; 4]), (0.0, 0.0));
    }

    #[test]
    fn aiming_follows_the_angles_of_the_simulation() {
        let at = |x, y| Position { x, y };
        assert_eq!(towards(at(5.0, 5.0), at(5.0, 5.0)), None);
        assert_eq!(towards(at(5.0, 5.0), at(9.0, 5.0)), Some(0.0));
        let down = towards(at(5.0, 5.0), at(5.0, 9.0)).unwrap();
        assert!((down - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    }
}
