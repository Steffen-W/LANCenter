//! `LANCenter` ohne Grafik, zum Testen von Verbindungen zwischen zwei Rechnern.
//! Der Testspieler läuft im Kreis und gibt regelmäßig den Zustand aus.

use std::{
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use lancenter_core::{Input, Predictor, TICK_RATE};
use lancenter_net::{HostConfig, Invite, Net, NetworkMode, Session, SessionState};
use lancenter_update::Release;

const USAGE: &str = "\
Aufruf:
  lancenter-headless host [--direct] [--hidden]   Runde eröffnen und Einladungscode ausgeben
  lancenter-headless join [--direct] CODE         Runde per Einladungscode beitreten
  lancenter-headless lan  [--direct]              erster gefundener Runde im LAN beitreten

  --direct   keine fremden Relay-Server benutzen
  --hidden   Runde nicht im LAN anzeigen";

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "error".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let (options, words): (Vec<_>, Vec<_>) =
        std::env::args().skip(1).partition(|argument| argument.starts_with("--"));
    if let Some(unknown) = options.iter().find(|o| !["--direct", "--hidden"].contains(&o.as_str()))
    {
        return Err(format!("Unbekannte Option {unknown}\n\n{USAGE}"));
    }
    let has = |option: &str| options.iter().any(|o| o == option);
    let mode = if has("--direct") { NetworkMode::DirectOnly } else { NetworkMode::Automatic };

    let net = Release::running().and_then(Net::new).map_err(|error| error.to_string())?;
    let words: Vec<_> = words.iter().map(String::as_str).collect();
    let session = match words.as_slice() {
        ["host"] => {
            net.host(HostConfig { name: "Testhost".into(), mode, visible_in_lan: !has("--hidden") })
        }
        ["join", code @ ..] if !code.is_empty() => {
            let invite = Invite::find_in(&code.join(" ")).map_err(|error| error.to_string())?;
            net.join(invite, "Testspieler".into(), mode)
        }
        ["lan"] => {
            let browser = net.browse_lan();
            let deadline = Instant::now() + Duration::from_secs(10);
            let game = loop {
                if let Some(game) = browser.games().into_iter().next() {
                    break game;
                }
                if Instant::now() > deadline {
                    return Err("Keine Runde im LAN gefunden".into());
                }
                std::thread::sleep(Duration::from_millis(50));
            };
            println!("Gefunden: {}", game.host_name);
            net.join(game.invite, "Testspieler".into(), mode)
        }
        _ => return Err(USAGE.into()),
    };
    let result = play(session);
    net.shutdown();
    result
}

fn play(mut session: Session) -> Result<(), String> {
    let stop = Arc::new(AtomicBool::new(false));
    std::thread::spawn({
        let stop = stop.clone();
        move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
            if runtime.is_ok_and(|runtime| runtime.block_on(tokio::signal::ctrl_c()).is_ok()) {
                stop.store(true, Ordering::Relaxed);
            }
        }
    });

    let mut predictor = Predictor::default();
    let mut current_epoch = 0;
    let mut printed_invite = None;
    let mut snapshots = 0;
    for tick in 0u32.. {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        if let Some(info) = session.host_info()
            && printed_invite.as_ref() != Some(&info)
        {
            println!("[{:?}] Einladung: {}", info.reachability, info.invite);
            printed_invite = Some(info);
        }
        match session.state() {
            SessionState::Ended(reason) => return Err(reason.to_string()),
            SessionState::Active { me, roster, epoch } => {
                if epoch != current_epoch {
                    predictor = Predictor::default();
                    current_epoch = epoch;
                }
                while let Some(snapshot) = session.poll_snapshot() {
                    snapshots += 1;
                    if let Some(player) = snapshot.players.iter().find(|p| p.id == me) {
                        predictor.reconcile(player.position, snapshot.acknowledged_input);
                    }
                }
                let phase = tick / (TICK_RATE / 2) % 4;
                let input = Input::new(phase == 0, phase == 2, phase == 3, phase == 1);
                session.send_input(predictor.advance(input));
                if tick.is_multiple_of(TICK_RATE) {
                    print!("{snapshots} Zustände/s |");
                    snapshots = 0;
                    for player in &roster.0 {
                        print!(" {}", player.name);
                        if let Some(link) = session.link(player.id) {
                            let path = if link.relayed { "Relay" } else { "direkt" };
                            print!(" ({path}, {} ms)", link.ping.as_millis());
                        }
                    }
                    println!();
                }
            }
            state if tick.is_multiple_of(TICK_RATE) => println!("{state:?}"),
            _ => {}
        }
        std::thread::sleep(Duration::from_secs(1) / TICK_RATE);
    }
    Ok(())
}
