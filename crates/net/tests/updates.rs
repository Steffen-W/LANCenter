//! Weitergabe von Updates zwischen Mitgliedern verschiedener Versionen.

#![allow(clippy::unwrap_used, reason = "Testcode")]

mod common;

use std::{fs, path::Path};

use common::{Device, code, release, signing_key, version, wait_for, wait_online};
use lancenter_net::{
    Entry, Group, Identity, Invite, Presence, SavedGroup, Transfer, TransferState, UpdateError,
};
use lancenter_update::{SigningKey, Trust, Version, platform, write_bundle};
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
fn install(name: &'static str, major: u16) -> (Device, TempDir) {
    let folder = tempfile::tempdir().unwrap();
    let release = release(version(major), folder.path());
    write_update(&release.bundle_path(), version(major), &signing_key());
    (Device::with_release(name, release), folder)
}

fn outcome(transfer: &Transfer) -> TransferState {
    wait_for("Übertragung", || match transfer.state() {
        state @ (TransferState::Received | TransferState::Failed(_)) => Some(state),
        _ => None,
    })
}

fn wait_other_version(group: &Group, other: &Device, major: u16) {
    wait_for("andere Version bemerkt", || {
        let presence = group.view().member(other.id())?.presence;
        (presence == Presence::OtherVersion(version(major))).then_some(())
    });
}

fn files(folder: &TempDir) -> usize {
    folder.path().read_dir().unwrap().count()
}

/// Dasselbe Gerät nach Installation und Neustart.
fn updated(device: &Device, major: u16) -> (Device, TempDir) {
    let (mut fresh, folder) = install(device.name, major);
    fresh.identity = device.identity.clone();
    (fresh, folder)
}

fn saved(group: &Group) -> SavedGroup {
    wait_for("gespeicherte Gruppe", || group.view().saved.clone())
}

#[test]
fn a_whole_group_updates_itself_without_a_new_code() {
    let (a, _folder_a) = install("A", 1);
    let (b, _folder_b) = install("B", 1);
    let group_a = a.create();
    let group_b = b.join(&code(&group_a));
    wait_online(&group_a, &["B"]);

    // C ist neuer und kennt nur A. Beide Seiten bemerken den Unterschied.
    let (c, _folder_c) = install("C", 2);
    let group_c = c.join(&code(&group_a));
    wait_other_version(&group_a, &c, 2);
    wait_other_version(&group_c, &a, 1);
    assert_eq!(group_c.view().member(a.id()).unwrap().name.as_str(), "A");

    let transfer = group_a.fetch_update(c.id());
    assert_eq!(outcome(&transfer), TransferState::Received);
    assert_eq!(transfer.take_update().unwrap().version(), version(2));
    assert!(transfer.take_update().is_none());
    // Die Übertragung stört die übrige Gruppe nicht.
    wait_online(&group_b, &["A"]);

    // A startet neu, findet C wieder und versorgt anschließend B.
    let saved_a = saved(&group_a);
    drop(group_a);
    let (a, _new_folder_a) = updated(&a, 2);
    let group_a = a.resume(saved_a);
    wait_online(&group_a, &["C"]);
    wait_other_version(&group_b, &a, 2);
    assert_eq!(outcome(&group_b.fetch_update(a.id())), TransferState::Received);

    let saved_b = saved(&group_b);
    drop(group_b);
    let (b, _new_folder_b) = updated(&b, 2);
    let group_b = b.resume(saved_b);
    wait_online(&group_b, &["A", "C"]);
    wait_online(&group_c, &["A", "B"]);
}

#[test]
fn an_older_newcomer_can_update_before_joining() {
    let (new, _folder) = install("Neu", 2);
    let (old, _old_folder) = install("Alt", 1);
    let group = new.create();
    let joining = old.join(&code(&group));
    wait_other_version(&joining, &new, 2);
    assert_eq!(outcome(&joining.fetch_update(new.id())), TransferState::Received);
    let saved = saved(&joining);
    drop(joining);
    let (fresh, _new_folder) = updated(&old, 2);
    wait_online(&fresh.resume(saved), &["Neu"]);
}

#[test]
fn a_new_version_shows_although_the_old_one_never_said_goodbye() {
    let (a, _folder_a) = install("A", 1);
    let (b, _folder_b) = install("B", 1);
    let group_a = a.create();
    let group_b = b.join(&code(&group_a));
    wait_online(&group_a, &["B"]);
    let saved_b = saved(&group_b);
    let (fresh, _new_folder) = updated(&b, 2);
    // Mitsamt allen Aufgaben, wie bei einem Absturz.
    drop(b.net);
    let _group = fresh.resume(saved_b);
    wait_other_version(&group_a, &fresh, 2);
}

#[test]
fn foreign_software_never_reaches_the_disk() {
    let attacker_key = SigningKey::from_bytes(&[66; 32]);
    let folder = tempfile::tempdir().unwrap();
    let mut forged = release(version(3), folder.path());
    forged.trust = Trust::new(attacker_key.verifying_key());
    write_update(&forged.bundle_path(), version(3), &attacker_key);
    let attacker = Device::with_release("Böse", forged);

    let (victim, victim_folder) = install("Opfer", 1);
    let files_before = files(&victim_folder);
    let group = victim.create();
    let _attack = attacker.join(&code(&group));
    wait_other_version(&group, &attacker, 3);
    let transfer = group.fetch_update(attacker.id());
    assert!(matches!(outcome(&transfer), TransferState::Failed(UpdateError::Bundle(_))));
    assert_eq!(files(&victim_folder), files_before);
}

#[test]
fn an_older_version_is_never_installed() {
    let (old, _folder) = install("Alt", 1);
    let (new, new_folder) = install("Neu", 2);
    let files_before = files(&new_folder);
    let group = new.create();
    let _old_group = old.join(&code(&group));
    wait_other_version(&group, &old, 1);
    let transfer = group.fetch_update(old.id());
    assert!(matches!(outcome(&transfer), TransferState::Failed(UpdateError::Bundle(_))));
    assert_eq!(files(&new_folder), files_before);
}

#[test]
fn updates_require_the_secret_and_a_bundle() {
    let (new, _folder) = install("Neu", 2);
    let (stranger, _stranger_folder) = install("Fremder", 1);
    let group = new.create();
    let other = Device::new("Ohne Paket");
    let other_group = other.create();
    let invite = Invite::find_in(&code(&group)).unwrap();
    let forged = Invite::with_secret_of(&invite, &Invite::find_in(&code(&other_group)).unwrap());

    // Mit falschem Geheimnis wird nicht einmal die Version verraten.
    let intruder = stranger.enter(Entry::Join(forged));
    assert_eq!(common::wait_end(&intruder), lancenter_net::EndReason::InvalidInvite);
    assert_eq!(group.view().members.len(), 1);

    let member = Device { identity: Identity::temporary(), ..Device::new("Mitglied") };
    let joined = member.join(&code(&other_group));
    wait_online(&joined, &["Ohne Paket"]);
    let transfer = joined.fetch_update(other.id());
    assert_eq!(outcome(&transfer), TransferState::Failed(UpdateError::Unavailable));
}
