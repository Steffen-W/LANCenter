//! Nachrichten zwischen Mitgliedern.
//!
//! Alles Wichtige läuft über einen zuverlässigen Stream je Verbindung, nur
//! Eingaben und Zustände der Echtzeitspiele über unzuverlässige Datagramme. Alles,
//! was aus dem Netz kommt, ist in der Größe begrenzt und wird beim Einlesen geprüft.

use std::{fmt, io, time::Duration};

use bytes::Bytes;
use iroh::endpoint::{Connection, ConnectionError, RecvStream, SendStream, VarInt};
use lancenter_arena as arena;
use lancenter_derby as derby;
use lancenter_games::Move;
use lancenter_realtime::Level;
use lancenter_scrapyard as scrapyard;
use lancenter_update::Version;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use subtle::ConstantTimeEq;

use crate::{
    contact::Contact,
    files::Offer,
    invite::Secret,
    matches::{MatchId, MatchInfo},
};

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
pub const MAX_GROUP_NAME_CHARS: usize = 24;
pub const MAX_PASSWORD_CHARS: usize = 24;

/// Gründe, aus denen eine Verbindung absichtlich geschlossen wird.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum CloseCode {
    /// Programm beendet; das Mitglied kommt vielleicht wieder.
    Offline = 0,
    /// Gruppe endgültig verlassen.
    Left = 1,
    Rejected = 2,
    ProtocolViolation = 3,
    /// Es gibt eine neuere Verbindung zwischen denselben Mitgliedern.
    Replaced = 4,
    /// Update oder Dateien vollständig übertragen.
    Delivered = 5,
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
        let name = cleaned(&raw, MAX_NAME_CHARS);
        Self(if name.is_empty() { "Spieler".into() } else { name })
    }
}

fn cleaned(raw: &str, max_chars: usize) -> String {
    let allowed = raw.trim().chars().filter(|&c| PlayerName::is_allowed(c));
    let name: String = allowed.take(max_chars).collect();
    name.trim().into()
}

/// Name der Gruppe, bereinigt wie ein [`PlayerName`]. Leer, solange niemand einen vergeben hat.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(from = "String")]
pub struct GroupName(String);

impl GroupName {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<String> for GroupName {
    fn from(raw: String) -> Self {
        Self(cleaned(&raw, MAX_GROUP_NAME_CHARS))
    }
}

/// Passwort für den Beitritt aus dem LAN, bereinigt wie ein Name. Leer heißt: ohne.
#[derive(Clone, Default, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(from = "String")]
pub struct Password(String);

impl Password {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<String> for Password {
    fn from(raw: String) -> Self {
        Self(cleaned(&raw, MAX_PASSWORD_CHARS))
    }
}

impl PartialEq for Password {
    /// Vergleicht in konstanter Zeit, wie beim Geheimnis der Gruppe.
    fn eq(&self, other: &Self) -> bool {
        self.0.as_bytes().ct_eq(other.0.as_bytes()).into()
    }
}

/// Das Passwort darf nicht in Protokolldateien landen.
impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(..)")
    }
}

/// Angabe zur Gruppe, die jedes Mitglied ändern kann. Der größere Stand gilt, bei
/// gleichzeitigen Änderungen also überall derselbe.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct Latest<T> {
    /// Zahl der Änderungen. Muss vor dem Wert stehen, weil sie zuerst verglichen wird.
    pub revision: u32,
    pub value: T,
}

impl<T: PartialEq> Latest<T> {
    /// `false`, wenn der Wert schon gilt.
    pub(crate) fn set(&mut self, value: T) -> bool {
        let changed = self.value != value;
        if changed {
            *self = Self { revision: self.revision.saturating_add(1), value };
        }
        changed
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

/// Erste Nachricht dessen, der die Verbindung aufbaut.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Hello {
    pub secret: Secret,
    /// Zufällig je Programmlauf. Daran erkennt die Gegenseite einen Neustart.
    pub session: u64,
    /// Noch mit niemandem verbunden, also ein Neuzugang in der Gruppe.
    pub entering: bool,
    /// Es besteht wirklich keine Verbindung, obwohl der andere das eben meinte.
    pub insist: bool,
    pub contact: Contact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum RejectReason {
    /// Das Geheimnis gehört nicht zu dieser Gruppe.
    InvalidInvite,
    Full,
}

/// Antwort auf [`Hello`].
#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum Reply {
    Welcome {
        session: u64,
        contact: Contact,
    },
    /// Zwischen den beiden gibt es bereits eine Verbindung oder gleich eine.
    Duplicate,
    Rejected(RejectReason),
}

/// Zuverlässige Nachrichten nach dem Handschlag.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) enum Message {
    /// Der Absender selbst und alle, mit denen er gerade verbunden ist.
    Contacts(Vec<Contact>),
    /// Spiel, das der Absender gerade ausrichtet.
    Match(Option<MatchInfo>),
    /// Anfrage an den, der das Spiel ausrichtet.
    Request { id: MatchId, request: Request },
    /// Es gibt keinen freien Platz mehr.
    Refused(MatchId),
    /// Alle Dateien, die der Absender gerade anbietet.
    Offers(Vec<Offer>),
    /// Name der Gruppe, wie ihn der Absender kennt.
    Title(Latest<GroupName>),
    /// Passwort der Gruppe, wie es der Absender kennt.
    Password(Latest<Password>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Request {
    Join,
    Leave,
    /// `turn` ist die Zahl der Züge, auf die sich der Zug bezieht. Doppelte und
    /// verspätete Züge fallen dadurch auf.
    Play {
        turn: u16,
        action: Move,
    },
    Rematch,
    /// Nur vom Starter: Die Partie beginnt mit denen, die Platz genommen haben. Für
    /// Brettspiele, die ihre Mitspieler vorher kennen müssen, und für Runden, zu denen noch
    /// nicht alle bereit sind.
    Begin,
    /// Nur vom Starter und nicht während einer Runde: ein Bot dieser Stufe kommt ins Spiel.
    AddBot(Level),
    /// Wie [`Self::AddBot`]: der zuletzt gekommene Bot geht.
    RemoveBot,
    /// Nur vom Starter: Arena oder Strecke für Blechschaden und Blechrennen.
    Choose(derby::Layout),
    /// Nur vom Starter: Die laufende Runde in Bombenarena, Blechschaden oder Blechrennen endet
    /// ohne Sieger.
    Abort,
}

/// Unzuverlässige Nachrichten der Echtzeitspiele. Die Spielnummer sortiert Nachzügler aus.
///
/// Jede reist in einem einzelnen Datagramm und muss deshalb klein bleiben, siehe
/// [`MAX_PACKET`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) enum Packet {
    ArenaInput { id: MatchId, input: arena::InputPacket },
    ArenaSnapshot { id: MatchId, snapshot: arena::Snapshot },
    ScrapyardInput { id: MatchId, input: scrapyard::InputPacket },
    ScrapyardSnapshot { id: MatchId, snapshot: scrapyard::Snapshot },
    DerbyInput { id: MatchId, input: derby::InputPacket },
    DerbySnapshot { id: MatchId, snapshot: derby::Snapshot },
}

impl Packet {
    pub(crate) fn id(&self) -> MatchId {
        match self {
            Self::ArenaInput { id, .. }
            | Self::ArenaSnapshot { id, .. }
            | Self::ScrapyardInput { id, .. }
            | Self::ScrapyardSnapshot { id, .. }
            | Self::DerbyInput { id, .. }
            | Self::DerbySnapshot { id, .. } => *id,
        }
    }
}

/// So groß darf ein [`Packet`] höchstens werden. QUIC befördert auf jedem Weg Pakete
/// von 1200 Bytes; davon gehen der eigene Kopf und die Verschlüsselung ab.
#[cfg(test)]
const MAX_PACKET: usize = 1000;

/// Größte zuverlässige Nachricht. Selbst die längste Kontaktliste passt hinein, sonst
/// könnte ein Mitglied mit absichtlich langen Adressen die Listen der anderen verhindern.
const MAX_FRAME: usize = 32 * 1024;

/// Länge der Nachricht am Anfang jedes Rahmens.
type Length = [u8; 2];

/// Serialisiert eine Nachricht mit vorangestellter Länge.
pub(crate) fn encode_frame<T: Serialize>(message: &T) -> io::Result<Bytes> {
    let placeholder = Length::default().to_vec();
    let mut frame = postcard::to_extend(message, placeholder).map_err(io::Error::other)?;
    let (length, payload) =
        frame.split_first_chunk_mut().ok_or_else(|| io::Error::other("empty frame"))?;
    *length = u16::try_from(payload.len())
        .ok()
        .filter(|&length| usize::from(length) <= MAX_FRAME)
        .ok_or_else(|| io::Error::other("message too large"))?
        .to_be_bytes();
    Ok(frame.into())
}

/// Schreibt eine Nachricht aus [`encode_frame`].
pub(crate) async fn send_frame(stream: &mut SendStream, frame: &[u8]) -> io::Result<()> {
    tokio::time::timeout(WRITE_TIMEOUT, stream.write_all(frame)).await??;
    Ok(())
}

pub(crate) async fn write_frame<T: Serialize>(
    stream: &mut SendStream,
    message: &T,
) -> io::Result<()> {
    send_frame(stream, &encode_frame(message)?).await
}

/// Schickt eine letzte Nachricht und wartet, bis sie angekommen ist.
pub(crate) async fn write_last<T: Serialize>(
    connection: &Connection,
    stream: &mut SendStream,
    message: &T,
) -> io::Result<()> {
    write_frame(stream, message).await?;
    stream.finish().ok();
    // Der Empfänger schließt, sobald er sie gelesen hat.
    tokio::time::timeout(Duration::from_secs(3), connection.closed()).await.ok();
    Ok(())
}

/// Liest eine Nachricht. Nicht abbruchsicher: nach einem Abbruch darf derselbe
/// Stream nicht weiter gelesen werden.
pub(crate) async fn read_frame<T: DeserializeOwned>(stream: &mut RecvStream) -> io::Result<T> {
    let mut length = Length::default();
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
    use std::sync::Arc;

    use iroh::{EndpointAddr, SecretKey};
    use lancenter_arena::{
        Bomb, Extra, ExtraKind, Input, MAX_BOMBS, MAX_EXTRAS, MAX_INPUTS_PER_PACKET, MAX_PLAYERS,
        Phase, PlayerId, PlayerState, Position, State, Tile,
    };

    use super::*;
    use crate::{
        contact::{MAX_ADDRESSES, MAX_RELAY_URL, usable},
        files::{MAX_OFFERS, OfferName},
        group::MAX_LINKED,
    };

    #[test]
    fn names_are_cleaned_up() {
        assert_eq!(PlayerName::from("  Jörg \n").as_str(), "Jörg");
        assert_eq!(PlayerName::from("\u{202e}\u{200b} ").as_str(), "Spieler");
        assert_eq!(PlayerName::from("x".repeat(500).as_str()).as_str().len(), MAX_NAME_CHARS);
    }

    #[test]
    fn the_latest_group_name_wins_everywhere() {
        let mut first = Latest::<GroupName>::default();
        assert!(first.set("  Freitags\u{202e}runde ".to_owned().into()));
        assert_eq!(first.value.as_str(), "Freitagsrunde");
        assert!(!first.set("Freitagsrunde".to_owned().into()));
        // Zwei benennen gleichzeitig um: Beide Seiten müssen sich auf denselben einigen.
        let (mut a, mut b) = (first.clone(), first.clone());
        a.set("A".to_owned().into());
        b.set("B".to_owned().into());
        assert_eq!(a.clone().max(b.clone()), b.clone().max(a));
        // Auch ein geleerter Name ist eine Änderung.
        assert!(b.clone().set(GroupName::default()));
        assert!(first < b);
    }

    #[test]
    fn frames_start_with_their_length_and_are_limited() {
        assert_eq!(encode_frame(&"abc").unwrap()[..], *b"\x00\x04\x03abc");
        // Ein Text braucht zusätzlich drei Bytes für seine eigene Länge.
        assert!(encode_frame(&"x".repeat(MAX_FRAME - 3)).is_ok());
        assert!(encode_frame(&"x".repeat(MAX_FRAME - 2)).is_err());
    }

    #[test]
    fn even_the_longest_contact_list_fits_into_a_frame() {
        let longest = || {
            let mut addr = EndpointAddr::new(SecretKey::generate().public());
            for number in 0..2 * MAX_ADDRESSES {
                let start = format!("https://{number:02}.example./");
                let path = "x".repeat(MAX_RELAY_URL - start.len() - 1);
                addr = addr.with_relay_url(format!("{start}{path}/").parse().unwrap());
            }
            let addr = usable(addr, None);
            assert_eq!(addr.addrs.len(), MAX_ADDRESSES);
            Contact { addr, name: "\u{1f3ae}".repeat(MAX_NAME_CHARS).as_str().into() }
        };
        let contacts = std::iter::repeat_with(longest).take(MAX_LINKED + 1).collect();
        assert!(encode_frame(&Message::Contacts(contacts)).unwrap().len() > MAX_FRAME / 2);
    }

    #[test]
    fn even_the_longest_offers_fit_into_a_frame() {
        let id = postcard::from_bytes(&[0xff; 32]).unwrap();
        let name = OfferName::from("\u{1f3ae}".repeat(1000));
        let offer = Offer { id, name, files: u32::MAX, bytes: u64::MAX };
        let offers = Message::Offers(vec![offer; MAX_OFFERS]);
        assert!(encode_frame(&offers).unwrap().len() < MAX_FRAME / 4);
    }

    #[test]
    fn names_from_the_network_are_cleaned_up_too() {
        let bytes = postcard::to_stdvec(&"böse\n\u{202e}Name").unwrap();
        let name: PlayerName = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(name.as_str(), "böseName");
    }

    #[test]
    fn even_the_fullest_arena_fits_into_a_datagram() {
        // Jeder Wert so, dass er die meisten Bytes braucht.
        let player = |id| PlayerState {
            id: PlayerId(id),
            ready: true,
            position: Position { x: f32::MAX, y: f32::MAX },
            alive: true,
            bombs: u8::MAX,
            range: u8::MAX,
            speed_extras: u8::MAX,
            score: u16::MAX,
        };
        let bomb = |tile| Bomb { tile, fuse: u8::MAX, range: u8::MAX, owner: PlayerId(u8::MAX) };
        let state = State {
            round: u16::MAX,
            phase: Phase::Over { winner: Some(PlayerId(u8::MAX)), ticks_left: u16::MAX },
            players: (0..MAX_PLAYERS as u8).map(player).collect(),
            blocks: Tile::all().collect(),
            flames: Tile::all().collect(),
            bombs: Tile::all().take(MAX_PLAYERS * usize::from(MAX_BOMBS)).map(bomb).collect(),
            extras: Tile::all()
                .take(MAX_EXTRAS)
                .map(|tile| Extra { tile, kind: ExtraKind::Speed })
                .collect(),
        };
        let snapshot = arena::Snapshot {
            tick: u32::MAX,
            acknowledged_input: u32::MAX,
            state: Arc::new(state),
        };
        let id: MatchId = postcard::from_bytes(&[0xff, 0xff, 0xff, 0xff, 0x0f]).unwrap();
        let fullest = postcard::to_stdvec(&Packet::ArenaSnapshot { id, snapshot }).unwrap();
        assert!(fullest.len() > MAX_PACKET / 3 && fullest.len() <= MAX_PACKET, "{}", fullest.len());

        let input = Input::towards(-1.0, -1.0).with_bomb(true).with_ready(true);
        let inputs = vec![input; MAX_INPUTS_PER_PACKET];
        let input = arena::InputPacket { newest: u32::MAX, inputs };
        let fullest = postcard::to_stdvec(&Packet::ArenaInput { id, input }).unwrap();
        assert!(fullest.len() <= MAX_PACKET / 10, "{}", fullest.len());
    }

    #[test]
    fn even_the_fullest_scrapyard_fits_into_a_datagram() {
        use scrapyard::{
            Action, Bonus, BonusKind, Enemy, EnemyKind, Event, EventKind, Layout, MAX_CRATES,
            MAX_ENEMIES, MAX_EVENTS, MAX_PROPS, MAX_SPARKS, MAX_STRIKES, Phase, PlayerState,
            Position, Prop, PropKind, Spark, State, Strike, StrikeKind, Tile, Upgrades, Weapon,
        };
        // Jeder Wert so, dass er die meisten Bytes braucht.
        let far = Position { x: f32::MAX, y: f32::MAX };
        let all_upgrades: Upgrades = postcard::from_bytes(&[0xff, 0xff, 0x03]).unwrap();
        let player = |id| PlayerState {
            id: PlayerId(id),
            position: far,
            aim: u8::MAX,
            health: u8::MAX,
            weapon: Weapon::Launcher,
            ammo: u8::MAX,
            unlocked: Weapon::Launcher,
            streak: u16::MAX,
            streak_ticks: u8::MAX,
            score: u32::MAX,
            wrecks: u16::MAX,
            rescues: u8::MAX,
            rescue: u8::MAX,
            grenades: u8::MAX,
            turret: true,
            upgrades: all_upgrades,
            chosen: true,
        };
        let last = Tile::all().last().unwrap();
        let prop = Prop { tile: last, kind: PropKind::Turret, health: u8::MAX };
        let strike = Strike { tile: last, kind: StrikeKind::Stomp, ticks_left: u8::MAX };
        let shot = EventKind::Shot {
            by: PlayerId(u8::MAX),
            aim: u8::MAX,
            reach: u8::MAX,
            weapon: Weapon::Launcher,
        };
        let state = State {
            round: u16::MAX,
            layout: Layout::Furnace,
            wave: u16::MAX,
            phase: Phase::Wave { remaining: u16::MAX },
            players: (0..scrapyard::MAX_PLAYERS as u8).map(player).collect(),
            enemies: vec![Enemy::new(u8::MAX, EnemyKind::Shredder, 1.0, far); MAX_ENEMIES],
            sparks: vec![Spark::new(u8::MAX, far); MAX_SPARKS],
            props: vec![prop; MAX_PROPS],
            crates: vec![last; MAX_CRATES],
            bonus: Some(Bonus { tile: last, kind: BonusKind::Nuke }),
            strikes: vec![strike; MAX_STRIKES],
            events: vec![Event { number: u8::MAX, kind: shot }; MAX_EVENTS],
        };
        let snapshot = scrapyard::Snapshot {
            tick: u32::MAX,
            acknowledged_input: u32::MAX,
            state: Arc::new(state),
        };
        let id: MatchId = postcard::from_bytes(&[0xff, 0xff, 0xff, 0xff, 0x0f]).unwrap();
        let fullest = postcard::to_stdvec(&Packet::ScrapyardSnapshot { id, snapshot }).unwrap();
        assert!(fullest.len() > MAX_PACKET / 3 && fullest.len() <= MAX_PACKET, "{}", fullest.len());

        let input = scrapyard::Input::towards(-1.0, -1.0)
            .aiming(-0.1)
            .acting(Action::Choose(u8::MAX))
            .holding(Weapon::Launcher);
        let inputs = vec![input; scrapyard::MAX_INPUTS_PER_PACKET];
        let input = scrapyard::InputPacket { newest: u32::MAX, inputs };
        let fullest = postcard::to_stdvec(&Packet::ScrapyardInput { id, input }).unwrap();
        assert!(fullest.len() <= MAX_PACKET / 10, "{}", fullest.len());
    }

    #[test]
    fn even_the_fullest_derby_fits_into_a_datagram() {
        use derby::{
            Body, CarClass, CarState, Dents, Event, EventKind, Layout, MAX_EVENTS, MAX_PROPS,
            Phase, Position, Prop, PropKind, Side, Spot, State,
        };
        // Jeder Wert so, dass er die meisten Bytes braucht.
        let far = Position { x: f32::MAX, y: f32::MAX };
        let car = |id| CarState {
            id: PlayerId(id),
            class: CarClass::Heavy,
            next_class: CarClass::Heavy,
            ready: true,
            present: true,
            body: Body {
                class: CarClass::Heavy,
                position: far,
                heading: 6.0,
                velocity: (-25.0, -25.0),
                spin: -20.0,
                steer: -1.0,
                height: 30.0,
                climb: -25.0,
                pitch: -1.0,
                roll: -3.0,
                tilting: (-20.0, -20.0),
            },
            health: u8::MAX,
            nitro: u8::MAX,
            boosting: true,
            dents: Dents { front: u8::MAX, back: u8::MAX, left: u8::MAX, right: u8::MAX },
            patience: u8::MAX,
            points: u16::MAX,
            wrecks: u8::MAX,
            gates: u8::MAX,
            place: u8::MAX,
            wins: u16::MAX,
        };
        let far = Spot::new(far);
        let prop = |id| Prop::new(id, PropKind::Barrel, far, f32::MAX);
        let someone = PlayerId(u8::MAX);
        let hit = EventKind::Hit {
            by: someone,
            victim: someone,
            side: Side::Right,
            damage: u8::MAX,
            at: far,
        };
        let state = State {
            round: u16::MAX,
            layout: Layout::Ring,
            next: Layout::Flyover,
            phase: Phase::Over { winner: Some(someone), ticks_left: u16::MAX },
            cars: (0..derby::MAX_PLAYERS as u8).map(car).collect(),
            props: (0..MAX_PROPS as u8).map(prop).collect(),
            ruins: derby::Ruins::default(),
            events: vec![Event { number: u8::MAX, kind: hit }; MAX_EVENTS],
        };
        let snapshot = derby::Snapshot {
            tick: u32::MAX,
            acknowledged_input: u32::MAX,
            state: Arc::new(state),
        };
        let id: MatchId = postcard::from_bytes(&[0xff, 0xff, 0xff, 0xff, 0x0f]).unwrap();
        let fullest = postcard::to_stdvec(&Packet::DerbySnapshot { id, snapshot }).unwrap();
        assert!(fullest.len() > MAX_PACKET / 3 && fullest.len() <= MAX_PACKET, "{}", fullest.len());

        let input = derby::Input::new(-1.0, -1.0)
            .with_handbrake(true)
            .with_nitro(true)
            .with_ready(true)
            .with_class(CarClass::Heavy);
        let inputs = vec![input; derby::MAX_INPUTS_PER_PACKET];
        let input = derby::InputPacket { newest: u32::MAX, inputs };
        let fullest = postcard::to_stdvec(&Packet::DerbyInput { id, input }).unwrap();
        assert!(fullest.len() <= MAX_PACKET / 10, "{}", fullest.len());
    }

    #[test]
    fn tiles_outside_the_field_do_not_arrive() {
        let inside = postcard::to_stdvec(&Tile::all().last()).unwrap();
        assert!(postcard::from_bytes::<Option<Tile>>(&inside).unwrap().is_some());
        let outside = [inside[0], inside[1] + 1];
        assert!(postcard::from_bytes::<Option<Tile>>(&outside).is_err());
    }
}
