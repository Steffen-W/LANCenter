//! Hinweisfenster des Betriebssystems. Sie erscheinen auch dann, wenn das eigene Fenster
//! nichts zeigt, und warten, bis man antwortet.

/// Zeigt eine Fehlermeldung.
pub(crate) fn show(text: &str) {
    present(text, false);
}

/// Stellt eine Frage, die sich mit Ja oder Nein beantworten lässt. Wo sich kein Fenster
/// zeigen lässt, gilt sie als verneint.
pub(crate) fn ask(text: &str) -> bool {
    present(text, true)
}

#[cfg(windows)]
#[expect(unsafe_code, reason = "Windows-Schnittstelle")]
fn present(text: &str, question: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_ICONERROR, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_YESNO, MessageBoxW,
    };
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (text, title) = (wide(text), wide("LANCenter"));
    let kind = if question { MB_YESNO | MB_ICONWARNING } else { MB_OK | MB_ICONERROR };
    // SAFETY: Beide Texte enden mit 0 und leben bis zum Ende des Aufrufs; ein
    // Nullzeiger als Fenster ist ausdrücklich erlaubt.
    let answer = unsafe {
        MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), kind | MB_SETFOREGROUND)
    };
    answer == IDYES
}

/// Hier gibt es ein Terminal, aber nicht überall ein Programm für solche Fenster.
#[cfg(not(windows))]
fn present(text: &str, question: bool) -> bool {
    eprintln!("{text}");
    question
        && crate::restart::command("zenity")
            .args(["--question", "--title=LANCenter", "--no-markup", "--text", text])
            .status()
            .is_ok_and(|status| status.success())
}
