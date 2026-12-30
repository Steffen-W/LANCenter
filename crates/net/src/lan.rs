//! Gruppensuche im lokalen Netzwerk über mDNS.

use std::{collections::BTreeMap, sync::Arc};

use data_encoding::BASE32_NOPAD;
use iroh::{
    Endpoint, EndpointAddr, EndpointId, SecretKey,
    address_lookup::{AddrFilter, EndpointInfo, UserData},
};
use iroh_mdns_address_lookup::{DiscoveryEvent, MdnsAddressLookup};
use lancenter_update::Version;
use n0_future::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::{
    PlayerName,
    invite::{Invite, Secret},
};

/// Eigener Dienstname, damit nur LANCenter-Gruppen auftauchen.
const SERVICE_NAME: &str = "lancenter";
/// Obergrenze, falls jemand das LAN mit Einträgen flutet.
const MAX_ENTRIES: usize = 64;

/// Im LAN gefundene Gruppe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanGroup {
    /// Sichtbare Mitglieder.
    pub names: Vec<PlayerName>,
    /// Einladung eines dieser Mitglieder. Ist die Gruppe verschlossen, nennt sie statt des
    /// Geheimnisses nur eine Kennung und taugt allein für [`crate::Entry::Unlock`].
    pub invite: Invite,
    /// Ob der Beitritt ein Passwort verlangt.
    pub locked: bool,
}

/// Zusatzdaten der Bekanntgabe. Das Geheimnis ist absichtlich dabei: Eine
/// Gruppe ohne Passwort steht jedem im LAN offen, aber niemandem außerhalb. Mit Passwort
/// steht an seiner Stelle [`Secret::tag`], und dahinter folgt [`LOCKED`].
/// Der Aufbau muss gleich bleiben, damit sich Versionen untereinander finden.
#[derive(Serialize, Deserialize)]
struct Announcement {
    version: Version,
    secret: Secret,
    name: PlayerName,
}

/// Ältere Versionen übergehen, was auf eine Bekanntgabe folgt.
const LOCKED: u8 = 1;

impl Announcement {
    fn encode(&self, locked: bool) -> Option<UserData> {
        let mut bytes = postcard::to_stdvec(self).ok()?;
        if locked {
            bytes.push(LOCKED);
        }
        UserData::try_from(BASE32_NOPAD.encode(&bytes)).ok()
    }

    /// Dazu, ob die Gruppe ein Passwort verlangt.
    fn decode(data: &UserData) -> Option<(Self, bool)> {
        let bytes = BASE32_NOPAD.decode(data.as_ref().as_bytes()).ok()?;
        let (announcement, rest) = postcard::take_from_bytes(&bytes).ok()?;
        Some((announcement, rest.first() == Some(&LOCKED)))
    }
}

/// Findet andere Mitglieder im LAN und macht das eigene dort bekannt, falls
/// `visible`. Als Gruppe erscheint es erst nach [`publish`]. Gilt, solange der
/// Rückgabewert existiert. Ohne Multicast läuft die Gruppe trotzdem, dann eben nur mit
/// den bekannten Adressen.
pub(crate) fn announce(endpoint: &Endpoint, visible: bool) -> Option<MdnsAddressLookup> {
    let mdns = MdnsAddressLookup::builder()
        .service_name(SERVICE_NAME)
        .addr_filter(AddrFilter::ip_only())
        .advertise(visible)
        .build(endpoint.id())
        .inspect_err(|error| tracing::warn!(%error, "LAN-Suche nicht möglich"))
        .ok()?;
    endpoint.address_lookup().ok()?.add(mdns.clone());
    Some(mdns)
}

/// Zeigt die Gruppe im LAN oder ändert, was dort über sie steht.
pub(crate) fn publish(
    endpoint: &Endpoint,
    version: Version,
    secret: Secret,
    name: &PlayerName,
    locked: bool,
) {
    let secret = if locked { secret.tag() } else { secret };
    let announcement = Announcement { version, secret, name: name.clone() };
    endpoint.set_user_data_for_address_lookup(announcement.encode(locked));
}

/// Was ein einzelnes Mitglied bekannt gibt.
type Sighting = (PlayerName, Invite, bool);

/// Für alle Mitglieder einer Gruppe gleich, auch wenn sich das Passwort erst herumspricht.
fn identity((_, invite, locked): &Sighting) -> Secret {
    if *locked { invite.secret } else { invite.secret.tag() }
}

/// Laufende LAN-Suche.
pub struct LanBrowser {
    groups: watch::Receiver<Arc<[LanGroup]>>,
    _cancel_on_drop: DropGuard,
}

impl LanBrowser {
    pub fn groups(&self) -> Arc<[LanGroup]> {
        self.groups.borrow().clone()
    }
}

pub(crate) fn channel(cancel: CancellationToken) -> (LanBrowser, watch::Sender<Arc<[LanGroup]>>) {
    let (publisher, groups) = watch::channel(Arc::default());
    (LanBrowser { groups, _cancel_on_drop: cancel.drop_guard() }, publisher)
}

pub(crate) async fn browse(
    own: Version,
    groups: watch::Sender<Arc<[LanGroup]>>,
    cancel: CancellationToken,
) {
    // Die Suche braucht nur irgendeine Kennung und gibt selbst nichts bekannt.
    let mdns = match MdnsAddressLookup::builder()
        .service_name(SERVICE_NAME)
        .advertise(false)
        .build(SecretKey::generate().public())
    {
        Ok(mdns) => mdns,
        Err(error) => return tracing::warn!(%error, "LAN-Suche nicht möglich"),
    };
    let mut events = mdns.subscribe().await;
    let mut found: BTreeMap<EndpointId, Sighting> = BTreeMap::new();
    loop {
        let event = tokio::select! {
            () = cancel.cancelled() => return,
            event = events.next() => event,
        };
        match event {
            Some(DiscoveryEvent::Discovered { endpoint_info, .. }) => {
                let id = endpoint_info.endpoint_id;
                if let Some(entry) = parse(&endpoint_info)
                    && (found.len() < MAX_ENTRIES || found.contains_key(&id))
                {
                    found.insert(id, entry);
                }
            }
            Some(DiscoveryEvent::Expired { endpoint_id }) => {
                found.remove(&endpoint_id);
            }
            Some(_) => {}
            None => return,
        }
        groups.send_replace(combine(found.values(), own).into());
    }
}

/// Fasst die Mitglieder derselben Gruppe zu einem Eintrag zusammen. Beigetreten
/// wird möglichst über jemanden mit derselben Version.
fn combine<'a>(entries: impl Iterator<Item = &'a Sighting>, own: Version) -> Vec<LanGroup> {
    let mut groups: Vec<(Secret, LanGroup)> = Vec::new();
    for sighting in entries {
        let id = identity(sighting);
        let (name, invite, locked) = sighting.clone();
        if let Some((_, group)) = groups.iter_mut().find(|(other, _)| *other == id) {
            group.names.push(name);
            if group.invite.version() != own {
                (group.invite, group.locked) = (invite, locked);
            }
        } else {
            groups.push((id, LanGroup { names: vec![name], invite, locked }));
        }
    }
    groups.into_iter().map(|(_, group)| group).collect()
}

fn parse(info: &EndpointInfo) -> Option<Sighting> {
    let (announcement, locked) = Announcement::decode(info.data.user_data()?)?;
    let addresses = info.data.addrs().filter(|address| address.is_ip()).cloned();
    let addr = EndpointAddr::from_parts(info.endpoint_id, addresses);
    let invite = Invite::new(announcement.version, addr, announcement.secret, None);
    Some((announcement.name, invite, locked))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longest_name_fits_into_the_announcement() {
        let announcement = Announcement {
            version: Version { dev: true, ..Version::new(u16::MAX, u16::MAX, u64::MAX) },
            secret: Secret::generate(),
            name: "🎮".repeat(50).as_str().into(),
        };
        let (decoded, locked) = Announcement::decode(&announcement.encode(true).unwrap()).unwrap();
        assert!(locked);
        assert_eq!(decoded.name, announcement.name);
        assert_eq!(decoded.secret, announcement.secret);
    }

    /// Schlägt dieser Test fehl, können sich ältere Versionen nicht mehr aktualisieren.
    #[test]
    fn announcement_format_never_changes() {
        let announcement = Announcement {
            version: Version::new(0, 2, 202_612_251_935),
            secret: postcard::from_bytes(&[9; 16]).unwrap(),
            name: "Anna".into(),
        };
        assert_eq!(
            announcement.encode(false).unwrap().as_ref(),
            "AABJ7OUG4XZAKAAJBEEQSCIJBEEQSCIJBEEQSCIJARAW43TB"
        );
        // Mit Passwort bleibt der Anfang gleich, und ältere Versionen lesen nur ihn.
        let locked = announcement.encode(true).unwrap();
        let bytes = BASE32_NOPAD.decode(locked.as_ref().as_bytes()).unwrap();
        let read: Announcement = postcard::from_bytes(&bytes).unwrap();
        assert_eq!((read.name, read.secret), (announcement.name, announcement.secret));
    }

    #[test]
    fn members_of_one_group_share_an_entry() {
        let version = |major| Version::new(major, 0, 0);
        let entry = |name: &str, major, secret: Secret| {
            let addr = EndpointAddr::new(SecretKey::generate().public());
            (PlayerName::from(name), Invite::new(version(major), addr, secret, None), false)
        };
        let (ours, other) = (Secret::generate(), Secret::generate());
        let entries =
            [entry("A", 1, ours), entry("X", 2, other), entry("B", 2, ours), entry("C", 1, ours)];
        let groups = combine(entries.iter(), version(2));
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].names, ["A".into(), "B".into(), "C".into()]);
        assert_eq!(groups[0].invite, entries[2].1);

        // Ein Passwort spricht sich herum: Es bleibt eine Gruppe, und ihr Geheimnis fehlt.
        let mut locked = entry("C", 1, ours.tag());
        locked.2 = true;
        assert_ne!(ours.tag(), ours);
        let groups = combine([&locked, &entries[0]].into_iter(), version(1));
        assert_eq!((groups.len(), groups[0].locked), (1, true));
    }
}
