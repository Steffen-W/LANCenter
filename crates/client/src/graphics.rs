//! Prüfung der Grafik beim Start: was der Rechner mitbringt, und ob überhaupt ein Bild
//! entsteht. Auf manchen Rechnern bleibt das Fenster schwarz, und ohne Bild lässt sich
//! auch die Einstellung „Einfache Grafik“ nicht erreichen.

use std::{ffi::CStr, path::Path};

use macroquad::{miniquad::gl, texture::get_screen_data, window::get_internal_gl};

/// Nach so vielen Bildern wird geprüft, ob etwas zu sehen ist. Nicht das erste, denn
/// manche Treiber liefern es noch nicht vollständig.
pub(crate) const CHECKED_FRAME: u32 = 3;

// Diese Namen kennt miniquad nicht.
const GL_RENDERER: u32 = 0x1F01;
const GL_SAMPLES: u32 = 0x80A9;

/// Schreibt Grafikkarte, Treiber und Kantenglättung ins Protokoll. Damit lässt sich ein
/// Problem aus der Ferne einem Rechner zuordnen.
#[expect(unsafe_code, reason = "Abfragen an OpenGL")]
pub(crate) fn log_driver() {
    let text = |name| {
        // SAFETY: Das Fenster ist offen, also gibt es einen Kontext in diesem Thread.
        let pointer = unsafe { gl::glGetString(name) };
        if pointer.is_null() {
            return "unbekannt".to_owned();
        }
        // SAFETY: OpenGL liefert einen Text mit 0 am Ende, der dem Treiber gehört und
        // bestehen bleibt.
        unsafe { CStr::from_ptr(pointer.cast()) }.to_string_lossy().into_owned()
    };
    let mut samples = 0;
    // SAFETY: Der Zeiger zeigt auf genau die eine Zahl, die diese Abfrage schreibt.
    unsafe { gl::glGetIntegerv(GL_SAMPLES, &raw mut samples) };
    tracing::info!(
        karte = text(GL_RENDERER),
        hersteller = text(gl::GL_VENDOR),
        opengl = text(gl::GL_VERSION),
        glaettung = samples,
        "Grafik"
    );
}

/// Ob das fertig gezeichnete Bild leer ist. Erst nach allem Zeichnen eines Bildes
/// aufrufen.
#[expect(unsafe_code, reason = "Zugriff auf den Zeichenpuffer von macroquad")]
pub(crate) fn shows_nothing() -> bool {
    // SAFETY: Nur im Thread des Fensters aufgerufen, und der Zugriff endet mit dieser Zeile.
    // Ohne das läge das Bild noch im Zwischenspeicher statt im Fenster.
    unsafe { get_internal_gl() }.flush();
    is_blank(&get_screen_data().bytes)
}

/// Leer heißt: überall dieselbe Farbe. Jede Ansicht zeigt mindestens Text.
fn is_blank(pixels: &[u8]) -> bool {
    let (pixels, _) = pixels.as_chunks::<4>();
    pixels.first().is_none_or(|first| pixels.iter().all(|pixel| pixel == first))
}

/// Frage, wenn mit voller Grafik kein Bild entsteht.
pub(crate) fn question() -> &'static str {
    "LANCenter kann auf diesem Rechner kein Bild zeigen.\n\n\
     Mit einfacher Grafik neu starten? Sie verzichtet auf geglättete Kanten und lässt \
     sich später in den Einstellungen wieder abschalten."
}

/// Hinweis, wenn auch mit einfacher Grafik kein Bild entsteht.
pub(crate) fn dead_end(logs: &Path) -> String {
    format!(
        "LANCenter kann auf diesem Rechner kein Bild zeigen, auch nicht mit einfacher \
         Grafik.\n\nMeist hilft es, den aktuellen Grafiktreiber zu installieren.\n\n\
         Das Protokoll liegt hier:\n{}",
        logs.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_is_blank_only_if_every_pixel_is_the_same() {
        assert!(is_blank(&[]));
        assert!(is_blank(&[0, 0, 0, 255, 0, 0, 0, 255]));
        assert!(is_blank(&[30, 31, 40, 255, 30, 31, 40, 255]));
        assert!(!is_blank(&[0, 0, 0, 255, 0, 0, 1, 255]));
    }
}
