//! Gemeinsame Hilfen der Integrationstests.
#![allow(dead_code, reason = "nicht jeder Test benutzt alles")]
#![allow(unreachable_pub, reason = "wird in jede Testdatei eingebunden")]
#![allow(clippy::unwrap_used, reason = "Testcode")]

use std::{
    path::Path,
    time::{Duration, Instant},
};

use lancenter_net::{
    EndReason, Entry, Group, GroupConfig, GroupStatus, GroupView, Identity, Invite, MatchInfo,
    MatchKey, MemberId, Net, NetworkMode, Presence, SavedGroup,
};
use lancenter_update::{Release, SigningKey, Trust, Version};

pub fn signing_key() -> SigningKey {
    SigningKey::from_bytes(&[42; 32])
}

pub fn version(major: u16) -> Version {
    Version::new(major, 0, 202_612_251_935)
}

/// Installation der angegebenen Version in einem eigenen Ordner.
pub fn release(version: Version, folder: &Path) -> Release {
    Release {
        version,
        trust: Trust::new(signing_key().verifying_key()),
        executable: folder.join("lancenter"),
    }
}

pub fn wait_for<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(Instant::now() < deadline, "Zeitüberschreitung: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Ein Rechner mit laufendem Programm.
pub struct Device {
    pub net: Net,
    pub identity: Identity,
    pub name: &'static str,
}

impl Device {
    pub fn new(name: &'static str) -> Self {
        Self::with_release(name, release(version(1), Path::new("nicht-vorhanden")))
    }

    pub fn with_release(name: &'static str, release: Release) -> Self {
        Self { net: Net::new(release).unwrap(), identity: Identity::temporary(), name }
    }

    pub fn id(&self) -> MemberId {
        self.identity.id()
    }

    /// Ohne fremde Server, damit die Tests auch offline laufen.
    pub fn enter(&self, entry: Entry) -> Group {
        self.net.enter(GroupConfig {
            identity: self.identity.clone(),
            name: self.name.into(),
            mode: NetworkMode::DirectOnly,
            visible_in_lan: false,
            entry,
        })
    }

    pub fn create(&self) -> Group {
        self.enter(Entry::Create)
    }

    pub fn join(&self, code: &str) -> Group {
        self.enter(Entry::Join(Invite::find_in(code).unwrap()))
    }

    pub fn resume(&self, saved: SavedGroup) -> Group {
        self.enter(Entry::Resume(saved))
    }
}

pub fn code(group: &Group) -> String {
    wait_for("Einladung", || group.view().invite.map(|info| info.invite.to_string()))
}

/// Namen aller, mit denen gerade eine Verbindung besteht.
pub fn online(view: &GroupView) -> Vec<String> {
    let mut names: Vec<_> = view
        .members
        .iter()
        .filter(|member| matches!(member.presence, Presence::Online(_)))
        .map(|member| member.name.to_string())
        .collect();
    names.sort();
    names
}

pub fn wait_online(group: &Group, names: &[&str]) {
    let mut last = Vec::new();
    wait_for(&format!("online: {names:?}"), || {
        let current = online(&group.view());
        let done = current == names;
        if current != last {
            last.clone_from(&current);
        }
        done.then_some(())
    });
}

pub fn wait_end(group: &Group) -> EndReason {
    wait_for("Ende", || match group.view().status {
        GroupStatus::Ended(reason) => Some(reason),
        _ => None,
    })
}

/// Wartet, bis ein Spiel in der Ansicht eine Bedingung erfüllt.
pub fn wait_match(
    group: &Group,
    what: &str,
    condition: impl Fn(&MatchInfo) -> bool,
) -> (MatchKey, MatchInfo) {
    wait_for(what, || group.view().matches.into_iter().find(|(_, info)| condition(info)))
}
