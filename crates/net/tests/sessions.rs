//! Ganze Runden über echte UDP-Verbindungen auf diesem Rechner, ohne fremde Server.

mod common;

use std::time::Duration;

use common::{MODE, end_reason, host, join, net, player_id, roster_size, wait_for};
use lancenter_core::{Input, InputPacket, MAX_PLAYERS, PlayerId, Position, Snapshot};
use lancenter_net::{EndReason, HostConfig, Invite, Session};

fn latest_snapshot(session: &mut Session) -> Snapshot {
    wait_for("Spielzustand", || std::iter::from_fn(|| session.poll_snapshot()).last())
}

fn position(session: &mut Session, id: PlayerId) -> Position {
    wait_for("Spielfigur", || {
        latest_snapshot(session).players.iter().find(|p| p.id == id).map(|p| p.position)
    })
}

#[test]
fn guest_joins_by_code_and_movement_reaches_everyone() {
    let (host_net, guest_net) = (net(), net());
    let (mut host, code) = host(&host_net);
    let mut guest = join(&guest_net, &format!("Hier ist der Code: {code}"), "Gast");
    let me = player_id(&guest);
    assert_ne!(me, player_id(&host));
    wait_for("Spielerliste", || (roster_size(&host) == 2).then_some(()));

    let before = position(&mut host, me);
    let right = Input::new(false, false, false, true);
    for newest in 1..=30 {
        guest.send_input(InputPacket { newest, inputs: vec![right; newest.min(12) as usize] });
        std::thread::sleep(Duration::from_millis(16));
    }
    wait_for("Bestätigung", || {
        (latest_snapshot(&mut guest).acknowledged_input == 30).then_some(())
    });
    let after = position(&mut host, me);
    assert!((after.x - before.x - 160.0).abs() < 1.0, "{before:?} -> {after:?}");
    wait_for("Verbindungsdaten", || guest.link(PlayerId(0)));
    assert!(!host.link(me).unwrap().relayed);

    drop(guest);
    guest_net.shutdown();
    wait_for("Abmeldung", || (roster_size(&host) == 1).then_some(()));
    drop(host);
    host_net.shutdown();
}

#[test]
fn guests_are_told_when_the_host_leaves() {
    let (host_net, guest_net) = (net(), net());
    let (host, code) = host(&host_net);
    let guest = join(&guest_net, &code, "Gast");
    player_id(&guest);
    drop(host);
    host_net.shutdown();
    assert_eq!(end_reason(&guest), EndReason::HostClosed);
}

#[test]
fn invite_of_another_round_is_rejected() {
    let net = net();
    let (host_a, code_a) = host(&net);
    let (_host_b, code_b) = host(&net);

    // Richtiger Rechner, aber das Geheimnis einer anderen Runde.
    let forged = Invite::with_secret_of(
        &Invite::find_in(&code_a).unwrap(),
        &Invite::find_in(&code_b).unwrap(),
    );
    let guest = net.join(forged, "Fremder".into(), MODE);
    assert_eq!(end_reason(&guest), EndReason::InvalidInvite);
    assert_eq!(roster_size(&host_a), 1);
}

#[test]
fn full_round_rejects_further_guests_until_a_seat_is_free() {
    let net = net();
    let (host, code) = host(&net);
    let mut guests: Vec<_> =
        (1..MAX_PLAYERS).map(|i| join(&net, &code, &format!("Gast {i}"))).collect();
    for guest in &guests {
        player_id(guest);
    }
    assert_eq!(end_reason(&join(&net, &code, "Zu spät")), EndReason::Full);

    guests.pop();
    wait_for("freier Platz", || (roster_size(&host) == MAX_PLAYERS - 1).then_some(()));
    player_id(&join(&net, &code, "Nachrücker"));
}

#[test]
#[ignore = "braucht ein Netzwerk mit Multicast, läuft beim Push"]
fn lan_browser_finds_visible_rounds_and_can_join() {
    let net = net();
    let name = format!("LAN-{}", std::process::id());
    let _host =
        net.host(HostConfig { name: name.as_str().into(), mode: MODE, visible_in_lan: true });
    let browser = net.browse_lan();
    let game = wait_for("LAN-Runde", || {
        browser.games().into_iter().find(|game| game.host_name.as_str() == name)
    });
    player_id(&net.join(game.invite, "Gast".into(), MODE));
}
