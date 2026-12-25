//! Gemeinsames Aussehen aller Spiele: kleine Brettspiele auf einem Tisch, von einer festen
//! Kamera aus gesehen. Alles entsteht im Code, ohne Bild- oder Modelldateien.
//!
//! Ein Spiel zeichnet so:
//!
//! ```ignore
//! let mut stage = ui.stage();
//! stage.begin(&VIEW);                       // Kamera festlegen, noch nichts zeichnen
//! stage.floor(Vec3::ZERO, vec2(30.0, 30.0), palette::TABLE);
//! stage.shadow(vec3(0.0, 0.0, 0.0), vec2(0.6, 0.6), 0.5);
//! stage.body(Body::Sphere, pose(vec3(0.0, 0.5, 0.0), Vec3::ONE), palette::seat(0));
//! stage.end();                              // jetzt erscheint alles auf einmal
//! drop(stage);
//! ui.text(…);                               // 2D liegt darüber
//! ```
//!
//! Die Welt ist rechtshändig: x nach rechts, y nach oben, z zum Betrachter. Eine Einheit
//! ist ungefähr ein Spielfeld. Der Tisch liegt bei y = 0.

// Ein Baukasten für alle Spiele: Nicht jedes braucht jedes Teil.
#![allow(dead_code, reason = "Baukasten")]

mod motion;
pub(crate) mod palette;
mod particles;
mod shapes;
mod stage;

#[allow(unused_imports, reason = "Baukasten")]
pub(crate) use self::{
    motion::{
        Spring, approach, drop_height, drop_time, ease_in_out, ease_out, overshoot, pulse, squash,
        wobble,
    },
    particles::{Burst, Kind},
    shapes::{Point, Ring, Shape},
    stage::{Body, DRAW_CALL_INDICES, DRAW_CALL_VERTICES, Layer, Paint, Stage, View, pose},
};
