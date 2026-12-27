//! Blechschaden und Blechrennen: Ablauf eines Bildes und Steuerung des eigenen Autos.
//!
//! - [`layout`]: Umrechnung zwischen Kacheln und Welt
//! - [`camera`]: feste Übersicht und mitfahrende Kamera
//! - [`render`]: Arena, Hindernisse und Schatten als Körper
//! - [`track`]: Fahrbahn und Tore der Rennstrecken
//! - [`laps`]: eigene Rundenzeiten
//! - [`cars`]: Körper der Autos samt Schäden
//! - [`effects`]: Funken, Trümmer, Rauch und Klänge
//! - [`hud`]: Tafeln und Texte darüber

mod camera;
mod cars;
mod effects;
mod hud;
mod laps;
mod layout;
mod render;
mod track;

use lancenter_derby::{CarClass, Input, Interpolator, PlayerId, Predictor, TICK_SECONDS};
use lancenter_net::{Group, GroupView, MatchId, MatchInfo, MatchKey};
use macroquad::prelude::*;

use self::{
    camera::Camera,
    effects::{Effects, Viewer},
    hud::Table,
    laps::Laps,
    render::{Scenery, Shot},
};
use crate::{
    games::realtime::{Pace, Wish},
    guide::guide,
    ui::Ui,
};

/// Zifferntasten für die Fahrzeugklassen.
const DIGITS: [KeyCode; CarClass::ALL.len()] =
    [KeyCode::Key1, KeyCode::Key2, KeyCode::Key3, KeyCode::Key4];

pub(crate) struct Derby {
    id: MatchId,
    predictor: Predictor,
    /// Runde, zu der die Vorhersage gehört.
    round: u16,
    /// Auto, für das sie gilt.
    driven: Option<CarClass>,
    interpolator: Interpolator,
    pace: Pace,
    /// Eigene Wahl des Autos; `None`, bis der erste Zustand die aktuelle nennt.
    class: Option<CarClass>,
    camera: Camera,
    effects: Effects,
    scenery: Scenery,
    laps: Laps,
}

impl Derby {
    pub(crate) fn new(id: MatchId) -> Self {
        Self {
            id,
            predictor: Predictor::default(),
            round: 0,
            driven: None,
            interpolator: Interpolator::default(),
            pace: Pace::new(),
            class: None,
            camera: Camera::default(),
            effects: Effects::default(),
            scenery: Scenery::default(),
            laps: Laps::default(),
        }
    }

    pub(crate) fn id(&self) -> MatchId {
        self.id
    }

    /// `chase` ist die Einstellung, ob die Kamera mitfährt.
    pub(crate) fn frame(
        &mut self,
        ui: &Ui,
        group: &mut Group,
        view: &GroupView,
        (key, info): (MatchKey, &MatchInfo),
        chase: &mut bool,
    ) {
        ui.animate();
        let seconds = get_frame_time();
        let me = info.seat(view.me).map(|seat| seat.id);
        self.read_controls(me, chase);
        self.simulate(group, me, seconds);

        let world = self.interpolator.state();
        let mut cars =
            self.interpolator.cars(if me.is_some() { self.predictor.lead() } else { 0.0 });
        // Beim Wechsel der Runde stünde das eigene Auto sonst schon am Start, während die
        // alte Runde noch zu sehen ist.
        let own = self
            .predictor
            .position(self.pace.alpha())
            .filter(|_| world.is_some_and(|world| world.round == self.round));
        if let (Some(own), Some(me)) = (own, me)
            && let Some(car) = cars.iter_mut().find(|car| car.id == me)
        {
            car.body = own;
        }

        let mut stage = ui.stage();
        let venue = world.map_or_else(Default::default, |world| (world.round, world.layout));
        let scene = self.camera.view(own.as_ref(), *chase, venue, seconds);
        stage.begin(&scene);
        // Pfeiltasten und Leertaste steuern hier das Auto und nicht den Fokus.
        ui.arcade(guide(info.kind()).name, layout::FIELD_AREA);
        if let Some(world) = world {
            let props = self.interpolator.props();
            let throttle = read_input().throttle();
            let viewer = Viewer { speaker: ui.speaker(), me, own, throttle };
            self.effects.observe(&mut stage, world, &cars, viewer, seconds);
            let shot = Shot {
                state: world,
                cars: &cars,
                props: &props,
                me,
                effects: &self.effects,
                eye: camera::eye(&scene),
                overview: self.camera.is_overview(),
                seconds,
                time: get_time(),
            };
            self.scenery.draw(&mut stage, &shot);
        }
        stage.end();

        let mine = me.and_then(|me| cars.iter().find(|car| car.id == me));
        let trouble = self.laps.guide(venue.1, mine, seconds);
        let table = Table {
            view,
            key,
            info,
            state: world,
            cars: &cars,
            me,
            class: self.class,
            chase: *chase,
            laps: &self.laps,
            trouble,
        };
        hud::labels(ui, &stage, &table, &self.effects);
        drop(stage);
        if let Some(world) = world
            && !self.camera.is_overview()
        {
            track::draw_map(ui, world, &cars, me);
        }
        let clicks = hud::sidebar(ui, &table);
        if let Some(me) = me {
            self.scenery.exhibit(&mut ui.stage(), &clicks.exhibits, me, get_time());
        }
        match clicks.wish {
            Some(Wish::AddBot(level)) => group.add_bot(level),
            Some(Wish::RemoveBot) => group.remove_bot(),
            None => {}
        }
        hud::banner(ui, &table);
        hud::notice(ui, &table, self.pace.is_stalled());
        self.class = clicks.class.or(self.class);
    }

    /// Merkt sich, was in diesem Bild gedrückt wurde. Zuschauer steuern nichts.
    fn read_controls(&mut self, me: Option<PlayerId>, chase: &mut bool) {
        let Some(me) = me else { return };
        if is_key_pressed(KeyCode::C) {
            *chase = !*chase;
        }
        let chosen = || Some(self.interpolator.state()?.car(me)?.next_class);
        self.class = self.class.or_else(chosen);
        for (key, class) in DIGITS.into_iter().zip(CarClass::ALL) {
            if is_key_pressed(key) {
                self.class = Some(class);
            }
        }
    }

    fn simulate(&mut self, group: &mut Group, me: Option<PlayerId>, elapsed: f32) {
        while let Some((id, snapshot)) = group.poll_derby_snapshot() {
            // Verspätete Zustände würden die Vorhersage zurückwerfen.
            if id != self.id || !self.interpolator.push(&snapshot) {
                continue;
            }
            self.pace.hear();
            if let Some(me) = me {
                self.predictor.reconcile(me, &snapshot);
                self.laps.observe(me, &snapshot);
                // Ein neues Auto steht sofort am Start, auch wenn das alte daneben stand.
                let driven = snapshot.state.car(me).map(|car| car.class);
                if (snapshot.state.round, driven) != (self.round, self.driven) {
                    self.predictor.snap();
                }
                (self.round, self.driven) = (snapshot.state.round, driven);
            }
        }
        for alpha in self.pace.steps(elapsed, TICK_SECONDS) {
            // Vor dem ersten Zustand ist die eigene Klasse noch unbekannt.
            if let (Some(_), Some(class)) = (me, self.class) {
                let input = read_input().with_class(class);
                group.send_derby_input(self.id, self.predictor.advance(input, alpha));
            }
        }
        self.interpolator.advance(elapsed);
    }
}

/// Was gerade gehalten wird.
fn read_input() -> Input {
    let down = |keys: [KeyCode; 2]| keys.into_iter().any(is_key_down);
    let axis = |low, high| f32::from(i8::from(down(high)) - i8::from(down(low)));
    let throttle = axis([KeyCode::S, KeyCode::Down], [KeyCode::W, KeyCode::Up]);
    let steering = axis([KeyCode::A, KeyCode::Left], [KeyCode::D, KeyCode::Right]);
    Input::new(throttle, steering)
        .with_handbrake(is_key_down(KeyCode::Space))
        .with_nitro(down([KeyCode::LeftShift, KeyCode::RightShift]))
}
