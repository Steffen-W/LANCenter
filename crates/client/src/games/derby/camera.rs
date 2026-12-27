//! Feste Übersicht und mitfahrende Kamera.

use std::f32::consts::PI;

use lancenter_derby::{Body, CAR_LENGTH, Layout, turn_between};
use macroquad::prelude::*;

use super::layout;
use crate::{
    games::realtime::FIELD_MIDDLE,
    scene::{View, approach, ease_in_out},
};

/// Blick auf eine ganze Arena, wie bei den anderen Echtzeitspielen.
const OVERVIEW: View = View {
    target: Vec3::new(0.0, 0.0, 0.2),
    distance: 100.0,
    pitch: 1.08,
    yaw: 0.0,
    fov: 0.27,
    fade: (22.0, 34.0),
    shift: Vec2::new(FIELD_MIDDLE - 640.0, 0.0),
};

/// Blick auf den ganzen Schauplatz. Strecken sind größer und stehen deshalb weiter weg.
fn overview(layout: Layout) -> View {
    let scale = layout::half(layout).x / layout::HALF.x;
    View {
        target: OVERVIEW.target + layout::middle(layout),
        distance: OVERVIEW.distance * scale,
        fade: (OVERVIEW.fade.0 * scale, OVERVIEW.fade.1 * scale),
        ..OVERVIEW
    }
}

/// Dauer des Flugs zwischen beiden Blicken.
const FLIGHT_SECONDS: f32 = 1.1;
/// So lange bleibt der Blick nach einem Totalschaden noch beim Wrack.
const FAREWELL_SECONDS: f32 = 1.1;
/// Weiter fährt in einem Bild niemand: ein Sprung an einen neuen Start.
const LEAP: f32 = 4.0;
/// Bis zu diesem Tempo in Kacheln pro Sekunde öffnet sich der Blick. Ab dem zweiten, das nur der
/// Düsenrenner oder Nitro erreicht, geht es noch etwas weiter.
const FAST: f32 = 16.0;
const RAPID: f32 = 13.0;
/// Drehungen bis hierhin (Bogenmaß pro Sekunde) sind gelenkt, schnellere geschleudert.
const STEERED_SPIN: f32 = 3.5;

/// Wo die mitfahrende Kamera gerade ist.
#[derive(Debug, Clone, Copy)]
struct Chase {
    /// Stelle des Autos im vorigen Bild.
    car: Vec3,
    /// Stelle, der die Kamera folgt; bei Fahrt etwas hinter dem Auto.
    place: Vec3,
    /// Höhe, geglättet: Ein Sprung soll das Bild heben und nicht mitreißen.
    lift: f32,
    /// Richtung, in die geblickt wird, als Drehung um die Hochachse. Läuft über einen
    /// Vollkreis hinaus weiter.
    facing: f32,
    /// Gewünschte Richtung im vorigen Bild, passend zu `facing` weitergezählt.
    wanted: f32,
    /// Wie weit der Blick geöffnet ist, von 0 (steht) bis 1 (rast), mit dem Düsenrenner etwas darüber.
    haste: f32,
    /// Um so viel ist das Auto länger als ein gewöhnliches.
    extra: f32,
}

impl Chase {
    fn behind(body: &Body) -> Self {
        let car = layout::ground(body.position);
        let facing = wanted_facing(body);
        let extra = body.class.size().0 - CAR_LENGTH;
        Self {
            car,
            place: car,
            lift: body.height,
            facing,
            wanted: facing,
            haste: haste(body),
            extra,
        }
    }

    fn follow(&mut self, body: &Body, seconds: f32) {
        let car = layout::ground(body.position);
        if car.distance(self.car) > LEAP {
            *self = Self::behind(body);
            return;
        }
        let trailed = |place, from, to| trail(place, from, to, 14.0, seconds);
        self.place = vec3(
            trailed(self.place.x, self.car.x, car.x),
            0.0,
            trailed(self.place.z, self.car.z, car.z),
        );
        self.car = car;
        self.lift = approach(self.lift, body.height, 6.0, seconds);
        // Wer geschleudert wird, soll sich drehen sehen, statt dass die Welt um ihn kreist.
        let rate = 5.0 * calm(body);
        let wanted = self.facing + turn_between(self.facing, wanted_facing(body));
        // Springt das Ziel auf die andere Seite, zählt nur, wohin es jetzt geht.
        let before = if (wanted - self.wanted).abs() > 1.0 { wanted } else { self.wanted };
        self.facing = trail(self.facing, before, wanted, rate, seconds);
        self.wanted = wanted;
        self.haste = approach(self.haste, haste(body), 3.0, seconds);
        self.extra = approach(self.extra, body.class.size().0 - CAR_LENGTH, 6.0, seconds);
    }

    fn view(&self) -> View {
        let ahead = vec3(self.facing.sin(), 0.0, self.facing.cos());
        View {
            target: self.place + ahead * 2.5 + Vec3::Y * (0.5 + self.lift),
            distance: 8.3 + 0.9 * self.haste + 1.6 * self.extra,
            pitch: 0.4,
            yaw: self.facing + PI,
            fov: 0.74 + 0.2 * self.haste,
            fade: (30.0, 62.0),
            shift: OVERVIEW.shift,
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct Camera {
    chase: Option<Chase>,
    /// Anteil des Flugs von der Übersicht zum Auto.
    flight: f32,
    round: u16,
    /// Sekunden, seit es kein eigenes Auto mehr gibt.
    alone: f32,
}

impl Camera {
    /// Blick für dieses Bild. `own` ist das eigene Auto, solange es fährt; ohne eines zeigt die
    /// Kamera die Übersicht, ebenso wenn `chase` nicht gewünscht ist. Mit einer neuen Runde
    /// springt sie an ihren Platz.
    pub(super) fn view(
        &mut self,
        own: Option<&Body>,
        chase: bool,
        (round, layout): (u16, Layout),
        seconds: f32,
    ) -> View {
        let overview = overview(layout);
        let seconds = seconds.clamp(0.0, 0.1);
        let fresh = std::mem::replace(&mut self.round, round) != round;
        match (own, &mut self.chase) {
            (Some(own), Some(follower)) if !fresh && self.flight > 0.0 => {
                follower.follow(own, seconds);
            }
            (Some(own), follower) => *follower = Some(Chase::behind(own)),
            (None, _) => {}
        }
        self.alone = if own.is_some() { 0.0 } else { self.alone + seconds };
        let near = chase && (own.is_some() || (!fresh && self.alone < FAREWELL_SECONDS));
        self.flight = if fresh {
            f32::from(near)
        } else {
            let step = seconds / FLIGHT_SECONDS;
            (self.flight + if near { step } else { -step }).clamp(0.0, 1.0)
        };
        match &self.chase {
            Some(follower) if self.flight > 0.0 => {
                between(&overview, &follower.view(), ease_in_out(self.flight))
            }
            _ => overview,
        }
    }

    /// Ob gerade nur die feste Übersicht zu sehen ist.
    pub(super) fn is_overview(&self) -> bool {
        self.flight <= 0.0
    }
}

/// Ort der Kamera zu einem Blick.
pub(super) fn eye(view: &View) -> Vec3 {
    let (sin, cos) = view.pitch.sin_cos();
    view.target + vec3(view.yaw.sin() * cos, sin, view.yaw.cos() * cos) * view.distance
}

/// Folgt einem Ziel, das während `seconds` gleichmäßig von `from` nach `to` läuft. Anders als
/// mit [`approach`] kommt so bei jeder Bildrate dasselbe heraus, auch bei schneller Fahrt.
fn trail(current: f32, from: f32, to: f32, rate: f32, seconds: f32) -> f32 {
    if seconds <= 0.0 {
        return current;
    }
    let lag = (to - from) / seconds / rate;
    to - lag + (current - from + lag) * (-rate * seconds).exp()
}

/// Von 1, solange gelenkt wird, gegen 0, je heftiger das Auto geschleudert wird.
fn calm(body: &Body) -> f32 {
    1.0 / (1.0 + (body.spin.abs() - STEERED_SPIN).max(0.0).powi(2))
}

/// Nach vorn und bei Fahrt mehr dorthin, wohin das Auto wirklich rutscht. Rückwärts zählt
/// allein, wohin es zeigt; sonst kreiste die Kamera bei jedem Zurücksetzen herum. Wer
/// geschleudert wird, zeigt überallhin, da zählt nur noch der Weg.
fn wanted_facing(body: &Body) -> f32 {
    let calm = calm(body);
    let straight = (body.forward_speed() / body.speed().max(1.0)).clamp(0.0, 1.0);
    let towards = layout::along(body.forward()) * 4.0 * calm
        + layout::along(body.velocity) * (1.0 + (straight - 1.0) * calm);
    towards.x.atan2(towards.z)
}

fn haste(body: &Body) -> f32 {
    let speed = body.speed();
    ease_in_out(speed / FAST) + 0.4 * ease_in_out((speed - RAPID) / 10.0)
}

/// Zwischen zwei Blicken. Abstand und Bildwinkel ändern sich im Verhältnis, damit das Bild
/// gleichmäßig größer wird.
fn between(from: &View, to: &View, amount: f32) -> View {
    let mix = |a: f32, b: f32| a + (b - a) * amount;
    let zoom = |a: f32, b: f32| a * (b / a).powf(amount);
    View {
        target: from.target.lerp(to.target, amount),
        distance: zoom(from.distance, to.distance),
        pitch: mix(from.pitch, to.pitch),
        yaw: from.yaw + turn_between(from.yaw, to.yaw) * amount,
        fov: zoom(from.fov, to.fov),
        fade: (mix(from.fade.0, to.fade.0), mix(from.fade.1, to.fade.1)),
        shift: from.shift.lerp(to.shift, amount),
    }
}

#[cfg(test)]
mod tests {
    use lancenter_derby::Position;

    use super::*;
    use crate::ui::SURFACE;

    fn body(x: f32, y: f32, heading: f32, speed: f32) -> Body {
        let velocity = (heading.cos() * speed, heading.sin() * speed);
        Body { velocity, ..Body::resting(Position { x, y }, heading) }
    }

    /// Wo ein Punkt der Welt auf der virtuellen Fläche erscheint, gerechnet wie auf der Bühne.
    fn project(view: &View, world: Vec3) -> Vec2 {
        let matrix = Mat4::perspective_rh_gl(view.fov, SURFACE.x / SURFACE.y, 1.0, 500.0)
            * Mat4::look_at_rh(eye(view), view.target, Vec3::Y);
        let clip = matrix * world.extend(1.0);
        assert!(clip.w > 0.0, "hinter der Kamera");
        (vec2(clip.x, -clip.y) / clip.w * 0.5 + Vec2::splat(0.5)) * SURFACE + view.shift
    }

    fn is_sound(view: &View) -> bool {
        view.target.is_finite()
            && [view.distance, view.pitch, view.yaw, view.fov, view.fade.0, view.fade.1]
                .into_iter()
                .all(f32::is_finite)
    }

    /// Fährt mit gleichmäßig drehendem Auto und liefert den letzten Blick.
    fn drive(rate: u32, spin: f32) -> View {
        let mut camera = Camera::default();
        let mut view = OVERVIEW;
        for frame in 0..=3 * rate {
            let time = frame as f32 / rate as f32;
            let heading = 0.3 + spin * time;
            let mut body = body(8.0 + 4.0 * time, 6.0 + time, heading, 0.0);
            (body.velocity, body.spin) = ((4.0, 1.0), spin);
            view = camera.view(Some(&body), true, (1, Layout::Pit), 1.0 / rate as f32);
        }
        view
    }

    #[test]
    fn the_overview_shows_the_whole_arena_beside_the_panels() {
        for layout in [Layout::Pit, Layout::Dirt] {
            for corner in layout::rim(layout, 0.5) {
                let point = project(&overview(layout), corner);
                let inside = (4.0..980.0).contains(&point.x) && (4.0..716.0).contains(&point.y);
                assert!(inside, "{layout:?}: {point}");
            }
        }
    }

    #[test]
    fn the_own_car_stays_in_sight_wherever_it_goes() {
        let mut camera = Camera::default();
        for frame in 0..2000 {
            let time = frame as f32 / 60.0;
            // Schlingernd, rückwärts und schleudernd kreuz und quer durch die Arena.
            let heading = 9.0 * (time * 0.7).sin();
            let position =
                Position { x: 16.0 + 14.0 * time.sin(), y: 10.0 + 8.0 * (time * 0.8).cos() };
            let velocity = (14.0 * time.cos(), -6.4 * (time * 0.8).sin());
            let spin = 6.3 * (time * 0.7).cos();
            let body = Body { velocity, spin, ..Body::resting(position, heading) };
            let view = camera.view(Some(&body), true, (1, Layout::Pit), 1.0 / 60.0);
            assert!(is_sound(&view));
            let point = project(&view, layout::ground(position));
            assert!((250.0..734.0).contains(&point.x), "{point} nach {time} s");
            assert!((250.0..640.0).contains(&point.y), "{point} nach {time} s");
        }
    }

    #[test]
    fn the_ride_does_not_depend_on_the_frame_rate() {
        for spin in [0.0, 1.5, 9.0] {
            let (slow, fast) = (drive(30, spin), drive(240, spin));
            assert!(slow.target.distance(fast.target) < 0.12, "{slow:?} {fast:?}");
            assert!(turn_between(slow.yaw, fast.yaw).abs() < 0.06, "{slow:?} {fast:?}");
            assert!((slow.fov - fast.fov).abs() < 0.01);
        }
    }

    #[test]
    fn reversing_does_not_swing_the_view_around() {
        let mut camera = Camera::default();
        let before = camera.view(Some(&body(10.0, 10.0, 0.0, 3.0)), true, (1, Layout::Pit), 0.016);
        let mut after = before;
        for frame in 0..60 {
            let x = 10.0 - frame as f32 * 0.05;
            after = camera.view(Some(&body(x, 10.0, 0.0, -3.0)), true, (1, Layout::Pit), 0.016);
        }
        assert!(turn_between(before.yaw, after.yaw).abs() < 0.01);
    }

    #[test]
    fn switching_flies_and_a_new_round_jumps() {
        let car = body(10.0, 10.0, 0.0, 0.0);
        let mut camera = Camera::default();
        camera.view(Some(&car), false, (1, Layout::Pit), 0.016);
        let mut distances = vec![OVERVIEW.distance];
        while distances.len() < 200 {
            distances.push(camera.view(Some(&car), true, (1, Layout::Pit), 0.016).distance);
        }
        assert!(distances.windows(2).all(|pair| pair[1] <= pair[0] && pair[1] > 0.8 * pair[0]));
        let near = distances.last().copied().unwrap();
        assert!(near < 10.0);
        // Nach dem Totalschaden bleibt der Blick kurz und fliegt dann zurück.
        let wrecked = camera.view(None, true, (1, Layout::Pit), 0.016);
        assert!((wrecked.distance - near).abs() < 0.1);
        for _ in 0..200 {
            camera.view(None, true, (1, Layout::Pit), 0.016);
        }
        assert!(camera.is_overview());
        let started = camera.view(Some(&body(3.0, 10.0, 0.0, 0.0)), true, (2, Layout::Pit), 0.016);
        assert!((started.distance - near).abs() < 0.1, "neue Runde: sofort beim Auto");
    }

    #[test]
    fn a_long_or_empty_frame_harms_nothing() {
        let mut camera = Camera::default();
        for seconds in [0.0, 0.0, 9.0, 1e-9, 0.016] {
            let view =
                camera.view(Some(&body(10.0, 10.0, 6.2, 11.0)), true, (1, Layout::Pit), seconds);
            assert!(is_sound(&view), "{seconds}: {view:?}");
        }
    }
}
