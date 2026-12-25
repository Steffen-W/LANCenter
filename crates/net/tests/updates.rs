//! Weitergabe von Updates zwischen Spielern verschiedener Versionen.

#![allow(clippy::unwrap_used, reason = "Testcode")]

mod common;

use std::{fs, path::Path};

use common::{
    MODE, end_reason, host, join, net, player_id, release, signing_key, version, wait_for,
};
use lancenter_net::{
    EndReason, HostUpdate, Invite, Net, Session, Transfer, TransferState, UpdateError,
};
use lancenter_update::{Bundle, SigningKey, Trust, Version, platform, write_bundle};
use tempfile::TempDir;

/// Mehrere Pakete groß, aber schnell genug für jeden Testlauf.
fn program() -> Vec<u8> {
    let mut state = 1u32;
    std::iter::repeat_with(|| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 24) as u8
    })
    .take(3_000_000)
    .collect()
}

fn write_update(path: &Path, version: Version, key: &SigningKey) {
    let programs = [("other".to_owned(), vec![1; 1000]), (platform(), program())];
    write_bundle(&mut fs::File::create(path).unwrap(), version, &programs, key).unwrap();
}

/// Installation mit Update-Paket zum Weitergeben.
fn install(major: u16) -> (Net, Bundle, TempDir) {
    let folder = tempfile::tempdir().unwrap();
    let release = release(version(major), folder.path());
    write_update(&release.bundle_path(), version(major), &signing_key());
    let bundle = release.bundle().unwrap();
    (Net::new(release).unwrap(), bundle, folder)
}

fn outcome(transfer: &Transfer) -> TransferState {
    wait_for("Übertragung", || match transfer.state() {
        state @ (TransferState::Received | TransferState::Delivered | TransferState::Failed(_)) => {
            Some(state)
        }
        _ => None,
    })
}

fn wait_for_offer(host: &Session) -> HostUpdate {
    wait_for("Angebot", || host.update())
}

fn files(folder: &TempDir) -> usize {
    folder.path().read_dir().unwrap().count()
}

#[test]
fn older_guest_updates_from_the_host() {
    let (host_net, _, _host_folder) = install(2);
    let (guest_net, _, _guest_folder) = install(1);
    let (host, code) = host(&host_net);
    let invite = Invite::find_in(&code).unwrap();
    assert_eq!(invite.version(), version(2));
    assert_eq!(end_reason(&join(&guest_net, &code, "Alt")), EndReason::VersionMismatch);

    let transfer = guest_net.fetch_update(invite, "Alt".into(), MODE);
    assert_eq!(outcome(&transfer), TransferState::Received);
    assert_eq!(transfer.take_update().unwrap().version(), version(2));
    assert!(transfer.take_update().is_none());
    // Der Host spielt unbeeindruckt weiter.
    player_id(&host);
}

#[test]
fn newer_guest_updates_the_host_after_consent() {
    let (host_net, _, _host_folder) = install(1);
    let (guest_net, bundle, _guest_folder) = install(2);
    let (host, code) = host(&host_net);
    let invite = Invite::find_in(&code).unwrap();

    let transfer = guest_net.offer_update(bundle.clone(), invite.clone(), "Neu".into(), MODE);
    let offered = HostUpdate::Offered { from: "Neu".into(), version: version(2) };
    assert_eq!(wait_for_offer(&host), offered);
    host.answer_update(false);
    assert_eq!(outcome(&transfer), TransferState::Failed(UpdateError::Declined));
    wait_for("Rücknahme", || host.update().is_none().then_some(()));

    let transfer = guest_net.offer_update(bundle, invite, "Neu".into(), MODE);
    wait_for_offer(&host);
    host.answer_update(true);
    assert_eq!(outcome(&transfer), TransferState::Delivered);
    assert_eq!(host.update(), Some(HostUpdate::Received));
    assert_eq!(host.take_update().unwrap().version(), version(2));
}

#[test]
fn offer_disappears_when_the_guest_gives_up() {
    let (host_net, _, _host_folder) = install(1);
    let (guest_net, bundle, _guest_folder) = install(2);
    let (host, code) = host(&host_net);
    let invite = Invite::find_in(&code).unwrap();
    let transfer = guest_net.offer_update(bundle, invite, "Neu".into(), MODE);
    wait_for_offer(&host);
    drop(transfer);
    wait_for("Rücknahme", || host.update().is_none().then_some(()));
}

#[test]
fn foreign_software_never_reaches_the_disk() {
    let attacker = SigningKey::from_bytes(&[66; 32]);
    let folder = tempfile::tempdir().unwrap();
    let mut forged = release(version(3), folder.path());
    forged.trust = Trust::new(attacker.verifying_key());
    write_update(&forged.bundle_path(), version(3), &attacker);
    let bundle = forged.bundle().unwrap();
    let attacker_net = Net::new(forged).unwrap();

    // Als Host …
    let (victim_net, _, victim_folder) = install(1);
    let files_before = files(&victim_folder);
    let (_attacker_host, code) = host(&attacker_net);
    let invite = Invite::find_in(&code).unwrap();
    let transfer = victim_net.fetch_update(invite, "Opfer".into(), MODE);
    assert!(matches!(outcome(&transfer), TransferState::Failed(UpdateError::Bundle(_))));

    // … und als Gast: Der Host wird gar nicht erst gefragt.
    let (victim, code) = host(&victim_net);
    let invite = Invite::find_in(&code).unwrap();
    let transfer = attacker_net.offer_update(bundle, invite, "Böse".into(), MODE);
    assert_eq!(outcome(&transfer), TransferState::Failed(UpdateError::Declined));
    assert_eq!(victim.update(), None);
    assert_eq!(files(&victim_folder), files_before);
}

#[test]
fn updates_require_a_valid_invite_and_a_bundle() {
    let (host_net, _, _folder) = install(2);
    let (_host, code) = host(&host_net);
    let without_bundle = net();
    let (_other, other_code) = host(&without_bundle);
    let (guest_net, _, _guest_folder) = install(1);

    let invite = Invite::find_in(&code).unwrap();
    let other = Invite::find_in(&other_code).unwrap();
    let forged = Invite::with_secret_of(&invite, &other);
    let transfer = guest_net.fetch_update(forged, "Fremder".into(), MODE);
    assert_eq!(outcome(&transfer), TransferState::Failed(UpdateError::InvalidInvite));

    let transfer = guest_net.fetch_update(other, "Gast".into(), MODE);
    assert_eq!(outcome(&transfer), TransferState::Failed(UpdateError::Unavailable));
}
