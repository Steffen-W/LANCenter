//! Gruppen über echte UDP-Verbindungen auf diesem Rechner, ohne fremde Server.

mod common;

use std::time::Duration;

use common::{Device, code, online, wait_end, wait_for, wait_online};
use lancenter_net::{
    EndReason, Entry, GroupConfig, Invite, MAX_MEMBERS, NetworkMode, Presence, SavedGroup,
};

fn saved(group: &lancenter_net::Group, others: usize) -> SavedGroup {
    wait_for("gespeicherte Gruppe", || {
        group.view().saved.clone().filter(|saved| saved.names().count() == others)
    })
}

#[test]
fn group_outlives_its_creator() {
    let [a, b, c, d] = ["A", "B", "C", "D"].map(Device::new);
    let group_a = a.create();
    let first_code = code(&group_a);
    let group_b = b.join(&format!("Hier ist der Code: {first_code}"));
    let group_c = c.join(&first_code);
    // B und C kannten nur A und finden sich trotzdem.
    wait_online(&group_a, &["B", "C"]);
    wait_online(&group_b, &["A", "C"]);
    wait_online(&group_c, &["A", "B"]);

    group_a.leave();
    wait_online(&group_b, &["C"]);
    wait_online(&group_c, &["B"]);
    // Wer verlässt, verschwindet ganz.
    assert_eq!(group_b.view().members.len(), 2);

    let group_d = d.join(&code(&group_c));
    wait_online(&group_d, &["B", "C"]);
    wait_online(&group_b, &["C", "D"]);
}

#[test]
fn members_return_without_a_new_code() {
    let [a, b, c] = ["A", "B", "C"].map(Device::new);
    let group_a = a.create();
    let group_b = b.join(&code(&group_a));
    let group_c = c.join(&code(&group_a));
    wait_online(&group_c, &["A", "B"]);
    let (saved_a, saved_b) = (saved(&group_a, 2), saved(&group_b, 2));

    // Programm schließen ist nicht dasselbe wie verlassen.
    drop(group_a);
    wait_for("A offline", || {
        let view = group_c.view();
        (view.member(a.id())?.presence == Presence::Offline).then_some(())
    });
    drop(group_b);
    wait_online(&group_c, &[]);

    // Die Datei übersteht das Speichern, danach geht es ohne Code weiter.
    let group_b = b.resume(SavedGroup::parse(&saved_b.to_string()).unwrap());
    wait_online(&group_c, &["B"]);
    let group_a = a.resume(saved_a);
    wait_online(&group_a, &["B", "C"]);
    wait_online(&group_b, &["A", "C"]);
}

#[test]
fn everyone_can_return_in_any_order() {
    let [a, b] = ["A", "B"].map(Device::new);
    let group_a = a.create();
    let group_b = b.join(&code(&group_a));
    let (saved_a, saved_b) = (saved(&group_a, 1), saved(&group_b, 1));
    drop((group_a, group_b));

    // Niemand da: Die Gruppe wartet einfach.
    let group_b = b.resume(saved_b);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(online(&group_b.view()), Vec::<String>::new());
    let group_a = a.resume(saved_a);
    wait_online(&group_a, &["B"]);
    wait_online(&group_b, &["A"]);
}

#[test]
fn simultaneous_connections_settle_quickly() {
    for _ in 0..5 {
        let [a, b, c] = ["A", "B", "C"].map(Device::new);
        let group_a = a.create();
        let group_b = b.join(&code(&group_a));
        let group_c = c.join(&code(&group_a));
        wait_online(&group_b, &["A", "C"]);
        wait_online(&group_c, &["A", "B"]);
        // Alle Verbindungen brechen ab, alle wählen einander gleichzeitig.
        for group in [&group_a, &group_b, &group_c] {
            group.interrupt();
        }
        wait_for("Abbruch", || (online(&group_a.view()).len() < 2).then_some(()));
        wait_online(&group_a, &["B", "C"]);
        wait_online(&group_b, &["A", "C"]);
        wait_online(&group_c, &["A", "B"]);
        // Danach bleibt es ruhig.
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(5));
            for group in [&group_a, &group_b, &group_c] {
                assert_eq!(online(&group.view()).len(), 2);
            }
        }
    }
}

#[test]
fn secret_of_another_group_is_rejected() {
    let [a, b, stranger] = ["A", "B", "Fremder"].map(Device::new);
    let (group_a, group_b) = (a.create(), b.create());
    // Richtiger Rechner, aber das Geheimnis einer anderen Gruppe.
    let forged = Invite::with_secret_of(
        &Invite::find_in(&code(&group_a)).unwrap(),
        &Invite::find_in(&code(&group_b)).unwrap(),
    );
    assert_eq!(wait_end(&stranger.enter(Entry::Join(forged))), EndReason::InvalidInvite);
    assert_eq!(group_a.view().members.len(), 1);
}

#[test]
fn another_device_at_a_known_address_does_not_get_in_the_way() {
    // Heimnetze vergeben oft dieselben privaten Adressen. Dann antwortet unter
    // einer davon womöglich ein fremdes LANCenter, und zwar als Erstes.
    let [a, stranger] = ["A", "Fremder"].map(Device::new);
    let (group, other) = (a.create(), stranger.create());
    let invite = Invite::find_in(&code(&group)).unwrap();
    let mixed = invite.with_addresses_of(&Invite::find_in(&code(&other)).unwrap());
    for _ in 0..10 {
        let b = Device::new("B");
        let joined = b.enter(Entry::Join(mixed.clone()));
        wait_online(&joined, &["A"]);
        joined.leave();
        b.net.shutdown();
    }
    assert_eq!(other.view().members.len(), 1);
}

#[test]
fn full_group_rejects_newcomers_until_someone_leaves() {
    let first = Device::new("A");
    let group = first.create();
    let code = code(&group);
    let devices: Vec<_> = (1..MAX_MEMBERS).map(|_| Device::new("Gast")).collect();
    let mut guests: Vec<_> = devices.iter().map(|device| device.join(&code)).collect();
    let everyone = |group: &lancenter_net::Group, count| {
        wait_for("alle verbunden", || (online(&group.view()).len() == count).then_some(()));
    };
    everyone(&group, MAX_MEMBERS - 1);
    for guest in &guests {
        everyone(guest, MAX_MEMBERS - 1);
    }
    let late = Device::new("Spät");
    assert_eq!(wait_end(&late.join(&code)), EndReason::Full);

    guests.pop().unwrap().leave();
    everyone(&group, MAX_MEMBERS - 2);
    let newcomer = late.join(&code);
    everyone(&newcomer, MAX_MEMBERS - 1);
}

#[test]
fn unreachable_inviter_is_reported() {
    let [a, b] = ["A", "B"].map(Device::new);
    let group = a.create();
    let code = code(&group);
    drop(group);
    a.net.shutdown();
    assert_eq!(wait_end(&b.join(&code)), EndReason::Unreachable);
}

#[test]
#[ignore = "braucht ein Netzwerk mit Multicast, läuft beim Push"]
fn lan_browser_finds_visible_groups_and_can_join() {
    let [a, b] = ["LAN-A", "LAN-B"].map(Device::new);
    let group = a.net.enter(GroupConfig {
        identity: a.identity.clone(),
        name: a.name.into(),
        mode: NetworkMode::DirectOnly,
        visible_in_lan: true,
        entry: Entry::Create,
    });
    let secret_source = Invite::find_in(&code(&group)).unwrap();
    let browser = b.net.browse_lan();
    let found = wait_for("Gruppe im LAN", || {
        browser.groups().iter().find(|g| g.invite.same_group(&secret_source)).cloned()
    });
    assert_eq!(found.names, ["LAN-A".into()]);
    let joined = b.enter(Entry::Join(found.invite));
    wait_online(&joined, &["LAN-A"]);
}
