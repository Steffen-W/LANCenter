//! `LANCenter` mit Fenster. Hier beginnt und endet das Programm.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{path::PathBuf, time::Duration};

mod app;
mod crash;
mod dialog;
mod files;
mod games;
mod graphics;
mod group;
mod guide;
mod log;
mod restart;
mod scene;
mod settings;
mod sound;
mod terminal;
mod ui;

use app::App;
use lancenter_net::{Net, Profile};
use lancenter_update::{Release, Version, cleanup, platform};
use macroquad::prelude::*;
use restart::{Handover, Restart};
use settings::Settings;
use ui::Ui;

fn main() {
    terminal::attach();
    // Damit prüft die Update-Installation, ob diese Version hier startet.
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("{}", Version::current());
        return;
    }
    // Vor allem anderen, denn unter Windows bliebe ein Absturz sonst unerklärt.
    let folder = settings::folder();
    crash::catch(folder.as_deref().map(log::folder));
    let folder = folder.expect("Kein Benutzerordner vorhanden");
    let mut handover = Restart::received();
    // Nach einem Neustart beendet sich die alte Instanz womöglich gerade noch.
    let patience = Duration::from_secs(if handover.updated || handover.again { 10 } else { 0 });
    let profile = Profile::open(&folder, patience);
    // Vor dem Fenster, denn gerade daran scheitert es auf manchen Rechnern.
    let logs = log::folder(&folder);
    log::start(&logs, if profile.is_first() { "lancenter" } else { "lancenter-2" });
    tracing::info!(
        version = %version_label(),
        platform = platform(),
        updated = handover.updated,
        id = %profile.identity().id().fmt_short(),
        "Programm gestartet"
    );
    tracing::info!(ordner = %logs.display(), "Protokoll");
    if let Some(problem) = profile.problem() {
        tracing::warn!("{problem}");
    }
    if std::env::args().nth(1).as_deref() == Some("--resume") {
        handover.resume(&profile);
    }
    // Schon hier, weil die Kantenglättung beim Öffnen des Fensters feststehen muss.
    let settings_file = Settings::file(&folder, profile.is_first());
    let settings = Settings::load(&settings_file, &folder);
    let mut window = Conf {
        window_title: "LANCenter".into(),
        window_width: 1280,
        window_height: 720,
        // Vierfach geglättete Kanten; bietet die Grafikkarte das nicht, wählt miniquad
        // das Nächstliegende.
        sample_count: if settings.simple_graphics { 1 } else { 4 },
        icon: Some(window_icon()),
        ..Default::default()
    };
    window.platform.swap_interval = Some(1);
    let config = macroquad::conf::Conf {
        miniquad_conf: window,
        draw_call_vertex_capacity: scene::DRAW_CALL_VERTICES,
        draw_call_index_capacity: scene::DRAW_CALL_INDICES,
        ..Default::default()
    };
    let start = Start { handover, profile, logs, settings, settings_file };
    macroquad::Window::from_config(config, run(start));
}

/// Symbol in Titelleiste und Taskleiste. Das der Datei setzt `build.rs`.
fn window_icon() -> miniquad::conf::Icon {
    fn pixels<const LENGTH: usize>(png: &[u8]) -> [u8; LENGTH] {
        let image = Image::from_file_with_format(png, Some(ImageFormat::Png));
        let bytes = image.expect("Das Symbol ist ein gültiges PNG").bytes;
        bytes.try_into().expect("Das Symbol hat die Größe aus seinem Dateinamen")
    }
    miniquad::conf::Icon {
        small: pixels(include_bytes!("../assets/icon/16.png")),
        medium: pixels(include_bytes!("../assets/icon/32.png")),
        big: pixels(include_bytes!("../assets/icon/64.png")),
    }
}

/// Version samt Commit, damit sich jeder Stand eindeutig zuordnen lässt.
pub(crate) fn version_label() -> String {
    format!("{} ({})", Version::current(), env!("LANCENTER_COMMIT"))
}

/// Was vor dem Öffnen des Fensters feststeht.
pub(crate) struct Start {
    pub handover: Handover,
    pub profile: Profile,
    /// Ordner der Protokolle.
    pub logs: PathBuf,
    pub settings: Settings,
    pub settings_file: PathBuf,
}

async fn run(start: Start) {
    tracing::info!("Fenster geöffnet");
    graphics::log_driver();
    let release = Release::running().expect("Pfad des Programms ist unbekannt");
    cleanup(&release);
    let net = Net::new(release.clone()).expect("Hintergrund-Threads lassen sich nicht starten");
    let mut ui = Ui::new(&start.settings);
    let mut app = App::new(&net, release, start);

    // Beim Schließen des Fensters erst ordentlich bei den anderen abmelden.
    prevent_quit();
    let mut again = false;
    let mut frame = 0u32;
    while !is_quit_requested() && !app.wants_restart() && !again {
        ui.begin_frame();
        app.frame(&net, &ui);
        ui.end_frame();
        frame = frame.saturating_add(1);
        // Wer nichts sieht, kann auch nichts einstellen.
        again = frame == graphics::CHECKED_FRAME
            && graphics::shows_nothing()
            && app.fall_back_to_simple_graphics();
        next_frame().await;
    }
    tracing::info!("Programm wird beendet");
    let restart = app.into_restart();
    net.shutdown();
    if let Some(restart) = restart {
        restart.launch();
    } else if again {
        restart::again();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn window_icon_has_the_expected_sizes() {
        super::window_icon();
    }
}
