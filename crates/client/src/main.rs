#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::time::Duration;

mod app;
mod arena;
mod connect_four;
mod focus;
mod group;
mod log;
mod restart;
mod settings;
mod ui;

use app::App;
use lancenter_net::{Net, Profile};
use lancenter_update::{Release, Version, cleanup, platform};
use macroquad::prelude::*;
use restart::Restart;
use ui::Ui;

fn main() {
    // Damit prüft die Update-Installation, ob diese Version hier startet.
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("{}", Version::current());
        return;
    }
    let mut config = Conf {
        window_title: "LANCenter".into(),
        window_width: 1280,
        window_height: 720,
        sample_count: 1,
        ..Default::default()
    };
    config.platform.swap_interval = Some(1);
    macroquad::Window::from_config(config, run());
}

/// Version samt Commit, damit sich jeder Stand eindeutig zuordnen lässt.
pub(crate) fn version_label() -> String {
    format!("{} ({})", Version::current(), env!("LANCENTER_COMMIT"))
}

async fn run() {
    let handover = Restart::received();
    // Nach einem Update beendet sich die alte Version womöglich gerade noch.
    let patience = Duration::from_secs(if handover.updated { 10 } else { 0 });
    let folder = settings::folder().expect("Kein Benutzerordner vorhanden");
    let profile = Profile::open(&folder, patience);
    log::start(&log::folder(&folder), if profile.is_first() { "lancenter" } else { "lancenter-2" });
    tracing::info!(
        version = %version_label(),
        platform = platform(),
        updated = handover.updated,
        id = %profile.identity().id().fmt_short(),
        "Programm gestartet"
    );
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
        next_frame().await;
    }
    tracing::info!("Programm wird beendet");
    let restart = app.into_restart();
    net.shutdown();
    if let Some(restart) = restart {
        restart.launch();
    }
}
