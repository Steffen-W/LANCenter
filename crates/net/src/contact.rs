//! Wie Mitglieder einander finden.

use std::{fmt, net::IpAddr};

use iroh::{EndpointAddr, TransportAddr};
use iroh_tickets::{ParseError, Ticket};
use serde::{Deserialize, Serialize};

use crate::{
    PlayerName,
    group::{MAX_LINKED, MemberId},
    invite::Secret,
};

/// Begrenzt sowohl die Länge von Einladungen als auch die Zahl der Ziele, die
/// fremde Angaben anwählen lassen können.
pub(crate) const MAX_ADDRESSES: usize = 12;
pub(crate) const MAX_RELAY_URL: usize = 200;

/// Name und Adressen eines Mitglieds. Aus dem Netz gelesene Adressen sind
/// bereits auf brauchbare beschränkt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "WireContact")]
pub(crate) struct Contact {
    pub(crate) addr: EndpointAddr,
    pub(crate) name: PlayerName,
}

#[derive(Deserialize)]
struct WireContact {
    addr: EndpointAddr,
    name: PlayerName,
}

impl From<WireContact> for Contact {
    fn from(wire: WireContact) -> Self {
        Self { addr: usable(wire.addr, None), name: wire.name }
    }
}

impl Contact {
    pub(crate) fn id(&self) -> MemberId {
        self.addr.id
    }
}

/// Kurzform für Protokolle, ohne Adressen.
impl fmt::Display for Contact {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.name, self.id().fmt_short())
    }
}

/// Alles, um nach einem Neustart ohne neue Einladung in die Gruppe zurückzukehren.
/// Enthält das Geheimnis der Gruppe und gehört daher nicht in fremde Hände.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedGroup {
    pub(crate) secret: Secret,
    /// Eigener Port, unter dem die anderen dieses Gerät kennen.
    pub(crate) port: u16,
    pub(crate) contacts: Vec<Contact>,
}

/// Neuere Versionen müssen ältere Dateien lesen können.
const FORMAT: u8 = 1;

#[derive(Serialize, Deserialize)]
struct WireGroup {
    secret: Secret,
    port: u16,
    contacts: Vec<Contact>,
}

impl SavedGroup {
    pub fn parse(text: &str) -> Option<Self> {
        Self::decode_string(text.trim()).ok()
    }

    /// Namen der anderen Mitglieder.
    pub fn names(&self) -> impl Iterator<Item = &PlayerName> {
        self.contacts.iter().map(|contact| &contact.name)
    }
}

impl fmt::Display for SavedGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.encode_string())
    }
}

impl Ticket for SavedGroup {
    const KIND: &'static str = "lancentergroup";

    fn encode_bytes(&self) -> Vec<u8> {
        let wire =
            WireGroup { secret: self.secret, port: self.port, contacts: self.contacts.clone() };
        postcard::to_extend(&wire, vec![FORMAT])
            .expect("Gruppe besteht nur aus serialisierbaren Feldern")
    }

    fn decode_bytes(bytes: &[u8]) -> Result<Self, ParseError> {
        let Some((&FORMAT, payload)) = bytes.split_first() else {
            return Err(ParseError::verification_failed("unknown format"));
        };
        let mut wire: WireGroup = postcard::from_bytes(payload)?;
        wire.contacts.truncate(MAX_LINKED);
        Ok(Self { secret: wire.secret, port: wire.port, contacts: wire.contacts })
    }
}

/// Behält die wichtigsten brauchbaren Adressen. `primary` ist die eigene Adresse
/// im eigentlichen Netzwerk; sie entfällt beim Kürzen zuletzt.
pub(crate) fn usable(mut addr: EndpointAddr, primary: Option<IpAddr>) -> EndpointAddr {
    let mut addresses: Vec<_> = addr.addrs.into_iter().filter(is_usable).collect();
    addresses.sort_by_key(|address| priority(address, primary));
    addresses.truncate(MAX_ADDRESSES);
    addr.addrs = addresses.into_iter().collect();
    addr
}

/// Nur Adressen, die von einem anderen Rechner aus sinnvoll erreichbar sind.
/// Relays werden ausschließlich über HTTPS angesprochen.
fn is_usable(address: &TransportAddr) -> bool {
    match address {
        TransportAddr::Relay(url) => url.scheme() == "https" && url.as_str().len() <= MAX_RELAY_URL,
        TransportAddr::Ip(address) => {
            let ip = address.ip();
            let link_local = match ip {
                IpAddr::V4(ip) => ip.is_link_local() || ip.is_broadcast(),
                IpAddr::V6(ip) => ip.is_unicast_link_local(),
            };
            address.port() != 0 && !ip.is_unspecified() && !ip.is_multicast() && !link_local
        }
        _ => false,
    }
}

/// Reihenfolge, falls gekürzt werden muss: Relay und Hauptadresse, öffentlich,
/// privat, Loopback.
fn priority(address: &TransportAddr, primary: Option<IpAddr>) -> u8 {
    match address {
        TransportAddr::Ip(address) if Some(address.ip()) == primary => 0,
        TransportAddr::Ip(address) if address.ip().is_loopback() => 3,
        TransportAddr::Ip(address) if is_public(address.ip()) => 1,
        TransportAddr::Ip(_) => 2,
        _ => 0,
    }
}

/// Ob eine Adresse grundsätzlich im Internet geroutet wird.
pub(crate) fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            let carrier_nat = a == 100 && (64..128).contains(&b);
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || carrier_nat)
        }
        // 2000::/3 ist der gesamte global vergebene Bereich.
        IpAddr::V6(ip) => ip.segments()[0] & 0xe000 == 0x2000,
    }
}
