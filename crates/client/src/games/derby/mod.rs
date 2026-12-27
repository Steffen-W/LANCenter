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

use lancenter_derby::{CarClass, Input, Interpolator, Phase, PlayerId, Predictor, TICK_SECONDS};
use lancenter_net::{Group, GroupView, MatchId, MatchInfo, MatchKey};
use macroquad::prelude::*;

use self::{
    camera::Camera,
    effects::{Effects, Viewer},
    hud::{Call, Table},
    laps::Laps,
    render::{Scenery, Shot},
};
use crate::{
    games::realtime::{Pace, Wish},
    guide::guide,
    ui::Ui,
};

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
    /// Ob man für die nächste Runde bereit ist.
    ready: bool,
    /// Ob rechts auch die Auswahl von Auto, Schauplatz und Bots steht.
    menu: bool,
    /// Ob zuletzt keine Runde lief; `None` vor dem ersten Zustand.
    calm: Option<bool>,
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
            ready: false,
            menu: true,
            calm: None,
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
            let mine = me.and_then(|me| world.car(me));
            let jet = mine.is_some_and(|car| car.class == CarClass::Jet);
            // Vor dem Start heult das Triebwerk nicht auf, auch wenn schon jemand Gas gibt.
            let held = jet && matches!(world.phase, Phase::Waiting | Phase::Countdown { .. });
            let throttle = if held { 0.0 } else { read_input().throttle() };
            let (speaker, layout) = (ui.speaker(), world.layout);
            let viewer = Viewer { speaker, me, own, throttle, layout, jet };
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
            ready: self.ready,
            menu: self.menu,
            chase: *chase,
            laps: &self.laps,
            trouble,
        };
        let near = !self.camera.is_overview();
        hud::thrill(ui, &self.effects, near, get_time());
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
        if clicks.abort {
            group.abort_round();
        }
        if let Some(layout) = clicks.venue {
            group.choose(layout);
        }
        let call = hud::banner(ui, &table);
        hud::notice(ui, &table, self.pace.is_stalled());
        self.class = clicks.class.or(self.class);
        match call {
            Some(Call::Ready) => self.ready = !self.ready,
            Some(Call::Begin) => group.begin_match(),
            None => {}
        }
    }

    /// Merkt sich, was in diesem Bild gedrückt wurde. Zuschauer steuern nichts.
    fn read_controls(&mut self, me: Option<PlayerId>, chase: &mut bool) {
        let Some(me) = me else { return };
        if is_key_pressed(KeyCode::C) {
            *chase = !*chase;
        }
        let chosen = || Some(self.interpolator.state()?.car(me)?.next_class);
        self.class = self.class.or_else(chosen);
        // Vor dem Start gibt es nichts zu lenken, da blättern auch die Lenktasten.
        let waiting = self.is_waiting();
        let pressed = |own, steering: [KeyCode; 2]| {
            is_key_pressed(own) || waiting && steering.into_iter().any(is_key_pressed)
        };
        if is_key_pressed(KeyCode::M) {
            self.menu = !self.menu;
        } else if !waiting && GAS.into_iter().any(is_key_pressed) {
            // Auch allein: Wer losfährt, will die Strecke sehen.
            self.menu = false;
        }
        if self.menu && pressed(KeyCode::Q, LEFT) {
            self.class = self.class.map(CarClass::preceding);
        }
        if self.menu && pressed(KeyCode::E, RIGHT) {
            self.class = self.class.map(CarClass::following);
        }
        if waiting && is_key_pressed(KeyCode::B) {
            self.ready = !self.ready;
        }
    }

    fn is_waiting(&self) -> bool {
        self.interpolator.state().is_some_and(|state| state.phase == Phase::Waiting)
    }

    fn simulate(&mut self, group: &mut Group, me: Option<PlayerId>, elapsed: f32) {
        while let Some((id, snapshot)) = group.poll_derby_snapshot() {
            // Verspätete Zustände würden die Vorhersage zurückwerfen.
            if id != self.id || !self.interpolator.push(&snapshot) {
                continue;
            }
            // Unterwegs zählt der Blick auf die Strecke; wer das Menü trotzdem will, holt es.
            let calm = matches!(snapshot.state.phase, Phase::Free | Phase::Waiting);
            if self.calm.replace(calm) != Some(calm) {
                self.menu = calm;
            }
            self.pace.hear();
            // Bereit ist man immer nur für eine Runde, und nur auf dem gezeigten Schauplatz.
            if snapshot.state.phase != Phase::Waiting || snapshot.state.round != self.round {
                self.ready = false;
            }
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
                let input = read_input().with_class(class).with_ready(self.ready);
                group.send_derby_input(self.id, self.predictor.advance(input, alpha));
            }
        }
        self.interpolator.advance(elapsed);
    }
}

const GAS: [KeyCode; 2] = [KeyCode::W, KeyCode::Up];
const LEFT: [KeyCode; 2] = [KeyCode::A, KeyCode::Left];
const RIGHT: [KeyCode; 2] = [KeyCode::D, KeyCode::Right];

/// Was gerade gehalten wird.
fn read_input() -> Input {
    let down = |keys: [KeyCode; 2]| keys.into_iter().any(is_key_down);
    let axis = |low, high| f32::from(i8::from(down(high)) - i8::from(down(low)));
    let throttle = axis([KeyCode::S, KeyCode::Down], GAS);
    let steering = axis(LEFT, RIGHT);
    Input::new(throttle, steering)
        .with_handbrake(is_key_down(KeyCode::Space))
        .with_nitro(down([KeyCode::LeftShift, KeyCode::RightShift]))
        .with_reset(is_key_down(KeyCode::R))
}
