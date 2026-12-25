//! Ausgaben im Terminal unter Windows.
//!
//! Ein Programm mit Fenster hat dort von sich aus keine Verbindung zu dem Terminal,
//! aus dem es gestartet wurde. Auf anderen Systemen ist nichts zu tun.

/// Schreibt Ausgaben in das Terminal, aus dem das Programm gestartet wurde. Per
/// Doppelklick gestartet oder bei umgeleiteter Ausgabe bleibt alles, wie es ist.
#[cfg(windows)]
#[expect(unsafe_code, reason = "Windows-Schnittstelle")]
pub(crate) fn attach() {
    use windows_sys::Win32::{
        Storage::FileSystem::{FILE_TYPE_UNKNOWN, GetFileType},
        System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE},
    };
    // SAFETY: Einfache Abfragen ohne Zeiger; ungültige Werte melden nur einen Fehler.
    unsafe {
        if GetFileType(GetStdHandle(STD_OUTPUT_HANDLE)) == FILE_TYPE_UNKNOWN {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn attach() {}
