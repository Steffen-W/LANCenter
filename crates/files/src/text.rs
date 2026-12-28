//! Größen und Zeiten in Worten.

use std::time::Duration;

/// Anzahl mit Punkten zwischen den Tausendern.
fn grouped(number: u32) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push('.');
        }
        text.push(digit);
    }
    text
}

/// Etwa „12.480 Dateien“.
pub fn files(count: u32) -> String {
    match count {
        0 => "keine Dateien".into(),
        1 => "1 Datei".into(),
        _ => format!("{} Dateien", grouped(count)),
    }
}

/// Etwa „1,8 GB“. Gerechnet wird mit Tausendern, wie es Hersteller und die meisten Programme tun.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} Bytes");
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = "KB";
    for larger in UNITS.into_iter().skip(1) {
        // Darüber stünde nach dem Runden „1000“.
        if value < 999.5 {
            break;
        }
        value /= 1000.0;
        unit = larger;
    }
    // Unter 9,95 bleibt es nach dem Runden bei einer Stelle vor dem Komma.
    let decimals = usize::from(value < 9.95);
    format!("{value:.decimals$} {unit}").replace('.', ",")
}

/// Etwa „4,2 MB/s“.
pub fn rate(bytes_per_second: u64) -> String {
    format!("{}/s", size(bytes_per_second))
}

/// Etwa „noch etwa 3 Minuten“, grob genug, um nicht ständig zu springen.
pub fn remaining(time: Duration) -> String {
    let seconds = time.as_secs();
    let minutes = (seconds + 30) / 60;
    match seconds {
        0..10 => "noch wenige Sekunden".into(),
        10..55 => format!("noch etwa {} Sekunden", (seconds + 5) / 10 * 10),
        55..90 => "noch etwa 1 Minute".into(),
        _ if minutes < 60 => format!("noch etwa {minutes} Minuten"),
        _ if minutes < 24 * 60 => {
            // Auf fünf Minuten genau.
            let minutes = (minutes + 2) / 5 * 5;
            format!("noch etwa {}:{:02} Stunden", minutes / 60, minutes % 60)
        }
        _ => "noch mehr als ein Tag".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_short_and_never_read_a_thousand() {
        for (bytes, text) in [
            (0, "0 Bytes"),
            (999, "999 Bytes"),
            (1000, "1,0 KB"),
            (9_949, "9,9 KB"),
            (9_960, "10 KB"),
            (999_499, "999 KB"),
            (999_500, "1,0 MB"),
            (240_000_000, "240 MB"),
            (1_800_000_000, "1,8 GB"),
            (5_000_000_000_000_000, "5000 TB"),
        ] {
            assert_eq!(size(bytes), text);
        }
        assert_eq!(files(1), "1 Datei");
        assert_eq!(files(480), "480 Dateien");
        assert_eq!(files(1_012_480), "1.012.480 Dateien");
    }

    #[test]
    fn forecasts_are_rounded() {
        for (seconds, text) in [
            (3, "noch wenige Sekunden"),
            (12, "noch etwa 10 Sekunden"),
            (54, "noch etwa 50 Sekunden"),
            (80, "noch etwa 1 Minute"),
            (90, "noch etwa 2 Minuten"),
            (3569, "noch etwa 59 Minuten"),
            (3570, "noch etwa 1:00 Stunden"),
            (7800, "noch etwa 2:10 Stunden"),
            (100_000, "noch mehr als ein Tag"),
        ] {
            assert_eq!(remaining(Duration::from_secs(seconds)), text);
        }
    }
}
