#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod restart;
mod round;
mod settings;
mod ui;
mod update;

use app::App;
use lancenter_net::Net;
use lancenter_update::{Release, Version, cleanup};
use macroquad::prelude::*;
use restart::Restart;
use ui::Ui;

fn main() {
    // Damit prüft die Update-Installation, ob diese Version hier startet.
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("{}", Version::current());
        return;
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();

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

async fn run() {
    let release = Release::running().expect("Pfad des Programms ist unbekannt");
    cleanup(&release);
    let net = Net::new(release.clone()).expect("Hintergrund-Threads lassen sich nicht starten");
    let mut ui = Ui::new();
    let mut app = App::new(&net, release, Restart::received());

    // Beim Schließen des Fensters erst ordentlich bei den Mitspielern abmelden.
    prevent_quit();
    while !is_quit_requested() && !app.wants_restart() {
        ui.begin_frame();
        app.frame(&net, &ui);
        next_frame().await;
    }
    let restart = app.into_restart();
    net.shutdown();
    if let Some(restart) = restart {
        restart.launch();
    }
}
