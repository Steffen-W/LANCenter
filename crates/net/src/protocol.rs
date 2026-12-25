//! Nachrichten zwischen Host und Mitspielern.
//!
//! Beitritt und Spielerliste laufen über einen zuverlässigen Stream, Eingaben
//! und Spielzustände über unzuverlässige Datagramme. Alles, was aus dem Netz
//! kommt, ist in der Größe begrenzt und wird beim Einlesen geprüft.

use std::{fmt, io, time::Duration};

use iroh::endpoint::{Connection, ConnectionError, RecvStream, SendStream, VarInt};
use lancenter_core::{MAX_PLAYERS, PlayerId};
use lancenter_update::Version;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::invite::Secret;

/// Protokollkennung des Spiels. Sie enthält die Version, deshalb kommt eine
/// Verbindung zwischen verschiedenen Versionen gar nicht erst zustande.
pub(crate) fn game_alpn(version: Version) -> Vec<u8> {
    format!("lancenter/{version}").into_bytes()
}
/// Zeit für den Austausch von [`Hello`] und [`Reply`].
pub(crate) const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Zeit, in der eine zuverlässige Nachricht angenommen sein muss.
pub(crate) const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

pub const MAX_NAME_CHARS: usize = 20;

/// Gründe, aus denen eine Verbindung absichtlich geschlossen wird.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CloseCode {
    Left = 0,
    HostClosed = 1,
    Rejected = 2,
    ProtocolViolation = 3,
    /// Derselbe Spieler hat sich neu verbunden.
    Replaced = 4,
}

impl CloseCode {
    pub(crate) fn close(self, connection: &Connection) {
        connection.close(self.into(), b"");
    }

    /// Ob die Gegenseite die Verbindung aus diesem Grund geschlossen hat.
    pub(crate) fn matches(self, error: &ConnectionError) -> bool {
        matches!(error, ConnectionError::ApplicationClosed(close) if close.error_code == self.into())
    }
}

impl From<CloseCode> for VarInt {
    fn from(code: CloseCode) -> Self {
        VarInt::from(code as u8)
    }
}

/// Anzeigename: ohne Steuerzeichen, gekürzt und nie leer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String")]
pub struct PlayerName(String);

impl PlayerName {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Ob ein Zeichen in Namen erlaubt ist. Unsichtbare Zeichen und solche, die
    /// die Schreibrichtung ändern, könnten andere Namen vortäuschen.
    pub fn is_allowed(c: char) -> bool {
        !c.is_control()
            && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    }
}

impl From<String> for PlayerName {
    fn from(raw: String) -> Self {
        let name: String =
            raw.trim().chars().filter(|&c| Self::is_allowed(c)).take(MAX_NAME_CHARS).collect();
        let name = name.trim();
        Self(if name.is_empty() { "Spieler".into() } else { name.into() })
    }
}

impl From<&str> for PlayerName {
    fn from(raw: &str) -> Self {
        raw.to_owned().into()
    }
}

impl fmt::Display for PlayerName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerInfo {
    pub id: PlayerId,
    pub name: PlayerName,
}

/// Erste Nachricht eines Mitspielers.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Hello {
    pub secret: Secret,
    pub name: PlayerName,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RejectReason {
    /// Der Einladungscode gehört nicht (mehr) zu dieser Runde.
    InvalidInvite,
    Full,
}

/// Antwort des Hosts auf [`Hello`].
#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum Reply {
    Welcome { you: PlayerId, roster: Roster },
    Rejected(RejectReason),
}

/// Aktuelle Spielerliste; der Host schickt sie nach jeder Änderung erneut.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<PlayerInfo>")]
pub struct Roster(pub Vec<PlayerInfo>);

impl TryFrom<Vec<PlayerInfo>> for Roster {
    type Error = &'static str;

    fn try_from(players: Vec<PlayerInfo>) -> Result<Self, Self::Error> {
        if players.len() > MAX_PLAYERS {
            return Err("too many players");
        }
        Ok(Self(players))
    }
}

/// Größte zuverlässige Nachricht.
const MAX_FRAME: usize = 8192;

/// Schreibt eine Nachricht mit vorangestellter Länge.
pub(crate) async fn write_frame<T: Serialize>(
    stream: &mut SendStream,
    message: &T,
) -> io::Result<()> {
    let payload = postcard::to_stdvec(message).map_err(io::Error::other)?;
    let length = u16::try_from(payload.len())
        .ok()
        .filter(|&length| usize::from(length) <= MAX_FRAME)
        .ok_or_else(|| io::Error::other("message too large"))?;
    let mut frame = length.to_be_bytes().to_vec();
    frame.extend(payload);
    tokio::time::timeout(WRITE_TIMEOUT, stream.write_all(&frame)).await??;
    Ok(())
}

/// Liest eine Nachricht. Nicht abbruchsicher: nach einem Abbruch darf derselbe
/// Stream nicht weiter gelesen werden.
pub(crate) async fn read_frame<T: DeserializeOwned>(stream: &mut RecvStream) -> io::Result<T> {
    let mut length = [0; 2];
    stream.read_exact(&mut length).await.map_err(io::Error::other)?;
    let length = usize::from(u16::from_be_bytes(length));
    if length > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "message too large"));
    }
    let mut payload = vec![0; length];
    stream.read_exact(&mut payload).await.map_err(io::Error::other)?;
    postcard::from_bytes(&payload).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned_up() {
        assert_eq!(PlayerName::from("  Jörg \n").as_str(), "Jörg");
        assert_eq!(PlayerName::from("\u{202e}\u{200b} ").as_str(), "Spieler");
        assert_eq!(PlayerName::from("x".repeat(500).as_str()).as_str().len(), MAX_NAME_CHARS);
    }

    #[test]
    fn names_from_the_network_are_cleaned_up_too() {
        let bytes = postcard::to_stdvec(&"böse\n\u{202e}Name").unwrap();
        let name: PlayerName = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(name.as_str(), "böseName");
    }

    #[test]
    fn oversized_roster_is_refused() {
        let player = PlayerInfo { id: PlayerId(0), name: "a".into() };
        let bytes = postcard::to_stdvec(&vec![player; MAX_PLAYERS + 1]).unwrap();
        assert!(postcard::from_bytes::<Roster>(&bytes).is_err());
    }
}
