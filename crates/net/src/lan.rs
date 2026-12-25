//! Spielsuche im lokalen Netzwerk über mDNS.

use std::collections::BTreeMap;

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

/// Eigener Dienstname, damit nur LANCenter-Runden auftauchen.
const SERVICE_NAME: &str = "lancenter";
/// Obergrenze, falls jemand das LAN mit Einträgen flutet.
const MAX_GAMES: usize = 32;

/// Im LAN gefundene Runde.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanGame {
    pub host_name: PlayerName,
    pub invite: Invite,
}

/// Zusatzdaten der Bekanntgabe. Das Geheimnis ist absichtlich dabei: Eine
/// sichtbare Runde steht jedem im LAN offen, aber niemandem außerhalb.
/// Der Aufbau muss gleich bleiben, damit sich Versionen untereinander finden.
#[derive(Serialize, Deserialize)]
struct Announcement {
    version: Version,
    secret: Secret,
    host_name: PlayerName,
}

impl Announcement {
    fn encode(&self) -> Option<UserData> {
        let bytes = postcard::to_stdvec(self).ok()?;
        UserData::try_from(BASE32_NOPAD.encode(&bytes)).ok()
    }

    fn decode(data: &UserData) -> Option<Self> {
        let bytes = BASE32_NOPAD.decode(data.as_ref().as_bytes()).ok()?;
        postcard::from_bytes(&bytes).ok()
    }
}

/// Macht die Runde im LAN bekannt, solange der Rückgabewert existiert.
/// Ohne Multicast läuft die Runde trotzdem, dann eben nur per Einladungscode.
pub(crate) fn advertise(
    endpoint: &Endpoint,
    version: Version,
    secret: Secret,
    host_name: &PlayerName,
) -> Option<MdnsAddressLookup> {
    let announcement = Announcement { version, secret, host_name: host_name.clone() };
    let mdns = MdnsAddressLookup::builder()
        .service_name(SERVICE_NAME)
        .addr_filter(AddrFilter::ip_only())
        .build(endpoint.id())
        .inspect_err(|error| tracing::warn!(%error, "LAN-Bekanntgabe nicht möglich"))
        .ok()?;
    endpoint.set_user_data_for_address_lookup(announcement.encode());
    endpoint.address_lookup().ok()?.add(mdns.clone());
    Some(mdns)
}

/// Laufende LAN-Suche.
pub struct LanBrowser {
    games: watch::Receiver<Vec<LanGame>>,
    _cancel_on_drop: DropGuard,
}

impl LanBrowser {
    pub fn games(&self) -> Vec<LanGame> {
        self.games.borrow().clone()
    }
}

pub(crate) fn channel(cancel: CancellationToken) -> (LanBrowser, watch::Sender<Vec<LanGame>>) {
    let (publisher, games) = watch::channel(Vec::new());
    (LanBrowser { games, _cancel_on_drop: cancel.drop_guard() }, publisher)
}

pub(crate) async fn browse(games: watch::Sender<Vec<LanGame>>, cancel: CancellationToken) {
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
    let mut found: BTreeMap<EndpointId, LanGame> = BTreeMap::new();
    loop {
        let event = tokio::select! {
            () = cancel.cancelled() => return,
            event = events.next() => event,
        };
        match event {
            Some(DiscoveryEvent::Discovered { endpoint_info, .. }) => {
                let id = endpoint_info.endpoint_id;
                if let Some(game) = parse(&endpoint_info)
                    && (found.len() < MAX_GAMES || found.contains_key(&id))
                {
                    found.insert(id, game);
                }
            }
            Some(DiscoveryEvent::Expired { endpoint_id }) => {
                found.remove(&endpoint_id);
            }
            Some(_) => {}
            None => return,
        }
        games.send_replace(found.values().cloned().collect());
    }
}

fn parse(info: &EndpointInfo) -> Option<LanGame> {
    let announcement = Announcement::decode(info.data.user_data()?)?;
    let addresses = info.data.addrs().filter(|address| address.is_ip()).cloned();
    let host = EndpointAddr::from_parts(info.endpoint_id, addresses);
    Some(LanGame {
        host_name: announcement.host_name,
        invite: Invite::new(announcement.version, host, announcement.secret, None),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longest_name_fits_into_the_announcement() {
        let announcement = Announcement {
            version: Version { major: u16::MAX, minor: u16::MAX, patch: u16::MAX },
            secret: Secret::generate(),
            host_name: "🎮".repeat(50).as_str().into(),
        };
        let decoded = Announcement::decode(&announcement.encode().unwrap()).unwrap();
        assert_eq!(decoded.host_name, announcement.host_name);
        assert_eq!(decoded.secret, announcement.secret);
    }
}
