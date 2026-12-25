//! `LANCenter` mit Fenster. Hier beginnt und endet das Programm.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{path::PathBuf, time::Duration};

mod app;
mod arena;
mod connect_four;
mod crash;
mod focus;
mod group;
mod log;
mod restart;
mod settings;
mod terminal;
mod ui;

use app::App;
use lancenter_net::{Net, Profile};
use lancenter_update::{Release, Version, cleanup, platform};
use macroquad::prelude::*;
use restart::{Handover, Restart};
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
    // Nach einem Update beendet sich die alte Version womöglich gerade noch.
    let patience = Duration::from_secs(if handover.updated { 10 } else { 0 });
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
    let mut config = Conf {
        window_title: "LANCenter".into(),
        window_width: 1280,
        window_height: 720,
        sample_count: 1,
        ..Default::default()
    };
    config.platform.swap_interval = Some(1);
    macroquad::Window::from_config(config, run(handover, folder, profile));
}

/// Version samt Commit, damit sich jeder Stand eindeutig zuordnen lässt.
pub(crate) fn version_label() -> String {
    format!("{} ({})", Version::current(), env!("LANCENTER_COMMIT"))
}

async fn run(handover: Handover, folder: PathBuf, profile: Profile) {
    tracing::info!("Fenster geöffnet");
    let release = Release::running().expect("Pfad des Programms ist unbekannt");
    cleanup(&release);
    let net = Net::new(release.clone()).expect("Hintergrund-Threads lassen sich nicht starten");
    let mut ui = Ui::new();
    let mut app = App::new(&net, release, (profile, folder), handover);

    // Beim Schließen des Fensters erst ordentlich bei den anderen abmelden.
    prevent_quit();
    while !is_quit_requested() && !app.wants_restart() {
        ui.begin_frame();
        app.frame(&net, &ui);
        ui.end_frame();
        next_frame().await;
    }
    tracing::info!("Programm wird beendet");
    let restart = app.into_restart();
    net.shutdown();
    if let Some(restart) = restart {
        restart.launch();
    }
}
