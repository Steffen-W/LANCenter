//! Gemeinsame Hilfen der Integrationstests.
#![allow(dead_code, reason = "nicht jeder Test benutzt alles")]
#![allow(unreachable_pub, reason = "wird in jede Testdatei eingebunden")]
#![allow(clippy::unwrap_used, reason = "Testcode")]

use std::{
    path::Path,
    time::{Duration, Instant},
};

use lancenter_core::PlayerId;
use lancenter_net::{
    EndReason, HostConfig, Invite, Net, NetworkMode, PlayerName, Session, SessionState,
};
use lancenter_update::{Release, SigningKey, Trust, Version};

/// Ohne fremde Server, damit die Tests auch offline laufen.
pub const MODE: NetworkMode = NetworkMode::DirectOnly;

pub fn signing_key() -> SigningKey {
    SigningKey::from_bytes(&[42; 32])
}

pub fn version(major: u16) -> Version {
    Version { major, minor: 0, patch: 0 }
}

/// Installation der angegebenen Version in einem eigenen Ordner.
pub fn release(version: Version, folder: &Path) -> Release {
    Release {
        version,
        trust: Trust::new(signing_key().verifying_key()),
        executable: folder.join("lancenter"),
    }
}

pub fn net() -> Net {
    Net::new(release(version(1), Path::new("nicht-vorhanden"))).unwrap()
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

pub fn host(net: &Net) -> (Session, String) {
    let session = net.host(HostConfig { name: "Host".into(), mode: MODE, visible_in_lan: false });
    let code = wait_for("Einladung", || session.host_info().map(|info| info.invite.to_string()));
    (session, code)
}

pub fn join(net: &Net, code: &str, name: &str) -> Session {
    net.join(Invite::find_in(code).unwrap(), PlayerName::from(name), MODE)
}

pub fn roster_size(session: &Session) -> usize {
    match session.state() {
        SessionState::Active { roster, .. } => roster.0.len(),
        _ => 0,
    }
}

pub fn player_id(session: &Session) -> PlayerId {
    wait_for("Beitritt", || match session.state() {
        SessionState::Active { me, .. } => Some(me),
        SessionState::Ended(reason) => panic!("beendet: {reason}"),
        _ => None,
    })
}

pub fn end_reason(session: &Session) -> EndReason {
    wait_for("Ende", || match session.state() {
        SessionState::Ended(reason) => Some(reason),
        _ => None,
    })
}
