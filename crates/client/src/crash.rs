//! Meldung bei einem Absturz.
//!
//! Unter Windows hat das Programm kein Terminal. Ohne diese Meldung würde es
//! einfach nicht starten, und niemand wüsste, warum.

use std::{
    panic,
    path::{Path, PathBuf},
    thread,
};

/// Fängt Abstürze ab diesem Moment ab. `logs` ist der Ordner der Protokolle, sofern
/// es einen gibt.
pub(crate) fn catch(logs: Option<PathBuf>) {
    let previous = panic::take_hook();
    let main = thread::current().id();
    panic::set_hook(Box::new(move |info| {
        let trace = std::backtrace::Backtrace::force_capture();
        tracing::error!("Absturz: {info}\n{trace}");
        previous(info);
        // Fehler in Hintergrundaufgaben beenden das Programm nicht.
        if thread::current().id() == main {
            report(info.payload_as_str().unwrap_or("unbekannt"), logs.as_deref());
        }
    }));
}

/// Zeigt den Grund und den Ort des Protokolls und wartet, bis man bestätigt.
fn report(reason: &str, logs: Option<&Path>) {
    show(&message(reason, logs));
}

fn message(reason: &str, logs: Option<&Path>) -> String {
    let advice = if is_graphics_problem(reason) {
        "\n\nEs fehlt Unterstützung für OpenGL. Meist hilft es, den aktuellen \
         Grafiktreiber zu installieren. Über Remotedesktop und in virtuellen \
         Maschinen ist OpenGL oft nicht verfügbar."
    } else {
        ""
    };
    let logs = logs
        .map(|logs| format!("\n\nDas Protokoll liegt hier:\n{}", logs.display()))
        .unwrap_or_default();
    format!("LANCenter musste beendet werden.\n\nGrund: {reason}{advice}{logs}")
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
    fn the_message_names_the_log_only_if_there_is_one() {
        let with = message("Grund A", Some(Path::new("ordner")));
        assert!(with.contains("Grund: Grund A") && with.ends_with("liegt hier:\nordner"));
        assert!(message("Grund B", None).ends_with("Grund: Grund B"));
    }

    #[test]
    fn missing_graphics_support_is_recognised() {
        assert!(is_graphics_problem("WGL_ARB_pixel_format is required"));
        assert!(is_graphics_problem("Failed to load opengl32.dll."));
        assert!(!is_graphics_problem("Pfad des Programms ist unbekannt"));
    }
}
