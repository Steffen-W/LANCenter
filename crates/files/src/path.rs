//! Prüfung von Pfaden aus dem Netz.
//!
//! Erlaubt ist nur, was unter Windows, Linux und macOS dasselbe bedeutet. Der Anbieter wendet
//! dieselbe Prüfung schon beim Einlesen an, damit ein Name nicht erst beim Empfänger scheitert.

/// So lang darf ein Name in Bytes sein. Linux und macOS lassen nicht mehr zu.
const MAX_NAME: usize = 255;
/// So lang darf ein ganzer Pfad in Bytes sein.
const MAX_PATH: usize = 2048;

/// Namen, unter denen Windows Geräte statt Dateien versteht, auch mit Endung.
const DEVICES: [&str; 6] = ["con", "prn", "aux", "nul", "conin$", "conout$"];
/// Dazu gehört jeweils eine Ziffer.
const NUMBERED_DEVICES: [&str; 2] = ["com", "lpt"];

/// Ob ein einzelner Datei- oder Ordnername überall gültig und harmlos ist.
pub(crate) fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        // Schließt `.` und `..` ein. Windows streicht beides am Ende stillschweigend.
        && !name.ends_with(['.', ' '])
        && !name.chars().any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
        && !is_device(name)
}

fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_lowercase();
    DEVICES.contains(&stem.as_str())
        || NUMBERED_DEVICES.iter().any(|device| {
            stem.strip_prefix(device).is_some_and(|rest| {
                let mut rest = rest.chars();
                matches!(rest.next(), Some('0'..='9' | '¹' | '²' | '³')) && rest.next().is_none()
            })
        })
}

/// Ob ein relativer Pfad mit `/` als Trenner nur aus gültigen Namen besteht.
pub(crate) fn is_valid(path: &str) -> bool {
    path.len() <= MAX_PATH && path.split('/').all(is_valid_name)
}

/// Danach gelten zwei Pfade auf Windows und macOS als derselbe.
pub(crate) fn folded(path: &str) -> String {
    path.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harmless_paths_are_allowed() {
        for path in ["a", ".config", "Mods/Größe 2/ä.txt", "a..b", "com", "com10.txt", "console"]
        {
            assert!(is_valid(path), "{path}");
        }
    }

    #[test]
    fn paths_never_leave_their_folder_or_name_a_device() {
        let long = "x".repeat(MAX_NAME + 1);
        let deep = "x/".repeat(MAX_PATH / 2) + "x";
        for path in [
            "",
            "/",
            "/etc/passwd",
            "..",
            "a/../b",
            "a/..",
            "./a",
            "a//b",
            "a/",
            r"a\b",
            r"..\a",
            "C:",
            "C:/a",
            "a:strom",
            "a\0",
            "a\nb",
            "a.",
            "a ",
            "con",
            "NUL.txt",
            "a/Com1",
            "lpt9.x",
            "aux .txt",
            "COM¹",
            "wer?",
            &long,
            &deep,
        ] {
            assert!(!is_valid(path), "{path}");
        }
    }
}
