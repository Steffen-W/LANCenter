//! Einladung in eine Gruppe und ihr Geheimnis.

use std::{fmt, net::IpAddr};

use iroh::EndpointAddr;
use iroh_tickets::{ParseError, Ticket};
use lancenter_update::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::contact::usable;

/// Zufälliges Geheimnis einer Gruppe. Nur wer es kennt, darf beitreten.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub(crate) struct Secret([u8; 16]);

impl Secret {
    pub(crate) fn generate() -> Self {
        Self(rand::random())
    }

    /// Kennung der Gruppe, die nichts über das Geheimnis verrät.
    pub(crate) fn tag(self) -> Self {
        let digest = Sha256::new().chain_update(b"LANCenter group").chain_update(self.0).finalize();
        let mut tag = [0; 16];
        tag.iter_mut().zip(digest).for_each(|(byte, source)| *byte = source);
        Self(tag)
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

/// Alles, was ein neues Mitglied zum Beitreten braucht.
///
/// Jedes Mitglied kann sie als Text verschicken, zum Beispiel über Discord. Der
/// enthaltene öffentliche Schlüssel stellt sicher, dass man wirklich bei diesem
/// Mitglied landet. Sie gilt, solange die Gruppe besteht.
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
    #[error("Der Einladungscode passt nicht zu dieser Spielversion")]
    UnknownFormat,
}

impl Invite {
    const MAX_CODE_LENGTH: usize = 2000;

    /// `primary` ist die wichtigste eigene Adresse, siehe [`usable`].
    pub(crate) fn new(
        version: Version,
        host: EndpointAddr,
        secret: Secret,
        primary: Option<IpAddr>,
    ) -> Self {
        Self { version, host: usable(host, primary), secret }
    }

    /// Einladung mit den Adressen der einen und dem Geheimnis der anderen Gruppe.
    #[cfg(feature = "test-util")]
    pub fn with_secret_of(host: &Self, other: &Self) -> Self {
        Self { secret: other.secret, ..host.clone() }
    }

    /// Dieselbe Einladung, ergänzt um die Adressen eines anderen Geräts. So sieht es
    /// aus, wenn zwei private Netzwerke dieselben Adressen vergeben.
    #[cfg(feature = "test-util")]
    pub fn with_addresses_of(&self, other: &Self) -> Self {
        let mut both = self.clone();
        both.host.addrs.extend(other.host.addrs.iter().cloned());
        both
    }

    /// So steht die Einladung im LAN, wenn die Gruppe ein Passwort hat.
    #[cfg(feature = "test-util")]
    pub fn without_secret(&self) -> Self {
        Self { secret: self.secret.tag(), ..self.clone() }
    }

    /// Ob beide Einladungen in dieselbe Gruppe führen.
    pub fn same_group(&self, other: &Self) -> bool {
        self.secret == other.secret
    }

    /// Spielversion des einladenden Mitglieds.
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
/// mehr lesen und sich folglich auch nicht mehr bei anderen aktualisieren.
const FORMAT: u8 = 2;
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

#[cfg(test)]
mod tests {
    use iroh::SecretKey;

    use super::*;
    use crate::contact::MAX_ADDRESSES;

    const PRIMARY: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, 20));

    fn invite(addresses: &[&str]) -> Invite {
        let mut host = EndpointAddr::new(SecretKey::generate().public())
            .with_relay_url("https://relay.example.org".parse().unwrap());
        for address in addresses {
            host = host.with_ip_addr(address.parse().unwrap());
        }
        Invite::new(Version::new(1, 2, 3), host, Secret::generate(), Some(PRIMARY))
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

    /// Schlägt dieser Test fehl, können sich ältere Versionen nicht mehr aktualisieren.
    #[test]
    fn code_format_never_changes() {
        const CODE: &str = "lancenteraiaafh52q3s7ebib5jfgyy7ctrjavpxvkb5rglwf7gkuo5vox27hxescd3vgsfcg2iwaeaa2nb2hi4dthixs64tfnrqxsltfpbqw24dmmuxg64thf4aqbqfiaeklr5icbeeqscijbeeqscijbeeqscijbe";
        let host = EndpointAddr::new(SecretKey::from_bytes(&[7; 32]).public())
            .with_relay_url("https://relay.example.org".parse().unwrap())
            .with_ip_addr("192.168.1.20:47800".parse().unwrap());
        let version = Version { dev: true, ..Version::new(0, 2, 202_612_251_935) };
        let invite = Invite::new(version, host, Secret([9; 16]), None);
        assert_eq!(invite.to_string(), CODE);
        assert_eq!(Invite::find_in(CODE), Ok(invite));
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
        assert_eq!(invite.host.addrs.len(), MAX_ADDRESSES);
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
