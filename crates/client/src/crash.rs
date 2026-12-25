//! Meldung bei einem Absturz.
//!
//! Unter Windows hat das Programm kein Terminal. Ohne diese Meldung würde es
//! einfach nicht starten, und niemand wüsste, warum.

use std::path::Path;

/// Zeigt den Grund und den Ort des Protokolls und wartet, bis man bestätigt.
pub(crate) fn report(reason: &str, logs: &Path) {
    let advice = if is_graphics_problem(reason) {
        "Es fehlt Unterstützung für OpenGL. Meist hilft es, den aktuellen \
                 Grafiktreiber zu installieren. Über Remotedesktop und in virtuellen \
                 Maschinen ist OpenGL oft nicht verfügbar.\n\n"
    } else {
        ""
    };
    show(&format!(
        "LANCenter musste beendet werden.\n\nGrund: {reason}\n\n{advice}\
         Das Protokoll liegt hier:\n{}",
        logs.display()
    ));
}

/// Erkennt Meldungen der Grafikbibliothek beim Öffnen des Fensters.
fn is_graphics_problem(reason: &str) -> bool {
    let reason = reason.to_ascii_lowercase();
    ["wgl", "opengl", "glx", "egl"].iter().any(|word| reason.contains(word))
}

#[cfg(windows)]
#[expect(unsafe_code, reason = "Windows-Schnittstelle")]
fn show(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW,
    };
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (text, title) = (wide(text), wide("LANCenter"));
    // SAFETY: Beide Texte enden mit 0 und leben bis zum Ende des Aufrufs; ein
    // Nullzeiger als Fenster ist ausdrücklich erlaubt.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

#[cfg(not(windows))]
fn show(text: &str) {
    eprintln!("{text}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_graphics_support_is_recognised() {
        assert!(is_graphics_problem("WGL_ARB_pixel_format is required"));
        assert!(is_graphics_problem("Failed to load opengl32.dll."));
        assert!(!is_graphics_problem("Pfad des Programms ist unbekannt"));
    }
}
