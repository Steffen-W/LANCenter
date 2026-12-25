use std::{fmt, net::IpAddr};

use iroh::{EndpointAddr, TransportAddr};
use iroh_tickets::{ParseError, Ticket};
use lancenter_update::Version;
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;

/// Zufälliges Geheimnis einer Runde. Nur wer es kennt, darf beitreten.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub(crate) struct Secret([u8; 16]);

impl Secret {
    pub(crate) fn generate() -> Self {
        Self(rand::random())
    }
}

impl PartialEq for Secret {
    /// Vergleicht in konstanter Zeit, damit sich nichts durch Zeitmessung erraten lässt.
    fn eq(&self, other: &Self) -> bool {
        self.0.ct_eq(&other.0).into()
    }
}

impl Eq for Secret {}

/// Das Geheimnis darf nicht in Protokolldateien landen.
impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// Alles, was ein Mitspieler zum Beitreten braucht.
///
/// Der Host verschickt sie als Text, zum Beispiel über Discord. Der enthaltene
/// öffentliche Schlüssel stellt sicher, dass man wirklich beim Host landet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invite {
    version: Version,
    pub(crate) host: EndpointAddr,
    pub(crate) secret: Secret,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InviteError {
    #[error("Kein Einladungscode gefunden")]
    NotFound,
    #[error("Der Einladungscode ist unvollständig oder beschädigt")]
    Damaged,
    #[error("Der Einladungscode stammt aus einer viel neueren Spielversion")]
    UnknownFormat,
}

impl Invite {
    /// Begrenzt sowohl die Länge des Codes als auch die Zahl der Ziele, die ein
    /// fremder Code anwählen lassen kann.
    const MAX_ADDRESSES: usize = 12;
    const MAX_CODE_LENGTH: usize = 2000;

    /// `primary` ist die wichtigste eigene Adresse; sie entfällt beim Kürzen zuletzt.
    pub(crate) fn new(
        version: Version,
        mut host: EndpointAddr,
        secret: Secret,
        primary: Option<IpAddr>,
    ) -> Self {
        let mut addresses: Vec<_> = host.addrs.into_iter().filter(is_usable).collect();
        addresses.sort_by_key(|address| priority(address, primary));
        addresses.truncate(Self::MAX_ADDRESSES);
        host.addrs = addresses.into_iter().collect();
        Self { version, host, secret }
    }

    /// Einladung mit den Adressen der einen und dem Geheimnis der anderen Runde.
    #[doc(hidden)]
    pub fn with_secret_of(host: &Self, other: &Self) -> Self {
        Self { secret: other.secret, ..host.clone() }
    }

    /// Spielversion des Hosts.
    pub fn version(&self) -> Version {
        self.version
    }

    /// Sucht den Einladungscode in beliebigem Text, etwa einer ganzen Chatnachricht.
    pub fn find_in(text: &str) -> Result<Self, InviteError> {
        let mut result = Err(InviteError::NotFound);
        for word in text.split(|c: char| !c.is_ascii_alphanumeric()) {
            if word.len() <= Self::KIND.len() || word.len() > Self::MAX_CODE_LENGTH {
                continue;
            }
            let word = word.to_ascii_lowercase();
            if !word.starts_with(Self::KIND) {
                continue;
            }
            match Self::decode_string(&word) {
                Ok(invite) => return Ok(invite),
                Err(ParseError::Verify { message: UNKNOWN_FORMAT, .. }) => {
                    result = Err(InviteError::UnknownFormat);
                }
                Err(_) if result == Err(InviteError::NotFound) => {
                    result = Err(InviteError::Damaged);
                }
                Err(_) => {}
            }
        }
        result
    }
}

impl fmt::Display for Invite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.encode_string())
    }
}

/// Aufbau des Codes. Ändert er sich, können ältere Versionen neue Einladungen nicht
/// mehr lesen und sich folglich auch nicht mehr beim Host aktualisieren.
const FORMAT: u8 = 1;
const UNKNOWN_FORMAT: &str = "unknown format";

#[derive(Serialize, Deserialize)]
struct WireInvite {
    version: Version,
    host: EndpointAddr,
    secret: Secret,
}

/// Format nach der Empfehlung von `iroh-tickets`: Präfix plus Base32 über Postcard.
/// Davor steht die Nummer des Aufbaus.
impl Ticket for Invite {
    const KIND: &'static str = "lancenter";

    fn encode_bytes(&self) -> Vec<u8> {
        let wire =
            WireInvite { version: self.version, host: self.host.clone(), secret: self.secret };
        postcard::to_extend(&wire, vec![FORMAT])
            .expect("Einladung besteht nur aus serialisierbaren Feldern")
    }

    fn decode_bytes(bytes: &[u8]) -> Result<Self, ParseError> {
        let Some((&format, payload)) = bytes.split_first() else {
            return Err(ParseError::verification_failed("empty"));
        };
        if format != FORMAT {
            return Err(ParseError::verification_failed(UNKNOWN_FORMAT));
        }
        let wire: WireInvite = postcard::from_bytes(payload)?;
        Ok(Self::new(wire.version, wire.host, wire.secret, None))
    }
}

/// Nur Adressen, die von einem anderen Rechner aus sinnvoll erreichbar sind.
/// Relays werden ausschließlich über HTTPS angesprochen.
fn is_usable(address: &TransportAddr) -> bool {
    match address {
        TransportAddr::Relay(url) => url.scheme() == "https",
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

#[cfg(test)]
mod tests {
    use iroh::SecretKey;

    use super::*;

    const PRIMARY: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, 20));

    fn invite(addresses: &[&str]) -> Invite {
        let mut host = EndpointAddr::new(SecretKey::generate().public())
            .with_relay_url("https://relay.example.org".parse().unwrap());
        for address in addresses {
            host = host.with_ip_addr(address.parse().unwrap());
        }
        Invite::new(
            Version { major: 1, minor: 2, patch: 3 },
            host,
            Secret::generate(),
            Some(PRIMARY),
        )
    }

    #[test]
    fn code_survives_being_pasted_from_a_chat() {
        let original = invite(&["192.168.1.20:47800", "[2001:db8::1]:47800"]);
        let code = original.to_string();
        assert!(code.len() < 400, "{} Zeichen", code.len());
        for text in [
            code.clone(),
            format!("Komm rein: {code} !"),
            format!("```\n{code}\n```"),
            format!("lancenter ist super\n`{}`", code.to_uppercase()),
        ] {
            assert_eq!(Invite::find_in(&text).as_ref(), Ok(&original), "{text}");
        }
    }

    #[test]
    fn problems_are_reported_precisely() {
        let original = invite(&["192.168.1.20:47800"]);
        let code = original.to_string();
        assert_eq!(Invite::find_in("hallo welt"), Err(InviteError::NotFound));
        assert_eq!(Invite::find_in(""), Err(InviteError::NotFound));
        assert_eq!(Invite::find_in(&code[..code.len() / 2]), Err(InviteError::Damaged));

        let mut bytes = original.encode_bytes();
        bytes[0] = FORMAT + 1;
        let other = format!(
            "{}{}",
            Invite::KIND,
            data_encoding::BASE32_NOPAD.encode(&bytes).to_lowercase()
        );
        assert_eq!(Invite::find_in(&other), Err(InviteError::UnknownFormat));
    }

    #[test]
    fn unusable_and_excess_addresses_are_dropped() {
        let many: Vec<String> = (1..100).map(|i| format!("10.0.0.{i}:5000")).collect();
        let mut addresses: Vec<&str> = many.iter().map(String::as_str).collect();
        addresses.extend([
            "0.0.0.0:1",
            "224.0.0.1:5",
            "1.2.3.4:0",
            "8.8.8.8:5000",
            "192.168.1.20:5000",
        ]);
        let invite = invite(&addresses);
        assert_eq!(invite.host.addrs.len(), Invite::MAX_ADDRESSES);
        assert_eq!(invite.host.relay_urls().count(), 1);
        for important in ["8.8.8.8:5000", "192.168.1.20:5000"] {
            assert!(invite.host.ip_addrs().any(|a| a.to_string() == important), "{important}");
        }
    }

    #[test]
    fn secret_is_not_printed() {
        assert_eq!(format!("{:?}", Secret::generate()), "Secret(..)");
    }
}
