//! Der Gruppen-Task.
//!
//! Er besitzt als einziger den gesamten Zustand: Mitglieder, Verbindungen und
//! Spiele. Er wartet nie auf ein einzelnes Mitglied; alles Langsame läuft in
//! eigenen Tasks und meldet sich über [`Event`] zurück.

use std::{
    collections::BTreeMap,
    io,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

use iroh::{Endpoint, Watcher, endpoint::Connection};
use lancenter_files::{ScanError, Source};
use lancenter_realtime::TICK_RATE;
use lancenter_update::{Release, Version};
use tokio::sync::{mpsc, watch};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::{
    GameKind, GroupName, Invite, NetworkMode, Password, PlayerName, SavedGroup,
    contact::{Contact, is_public},
    dial::{self, Reception},
    endpoint::{bind, local_port, primary_address},
    files::{self, DownloadError, Files, Job, MAX_OFFERS, Offer, Refusal, Route},
    group::{
        Command, Dialed, Driver, EndReason, Entry, Event, GroupConfig, GroupStatus, GroupView,
        InviteInfo, MAX_LINKED, MAX_MEMBERS, MatchKey, Member, MemberId, Notice, OfferInfo,
        Presence, Reachability,
    },
    invite::Secret,
    lan,
    link::{Departure, Link, LinkInfo, Streams, encode},
    matches::{Hosted, MatchInfo, Outcome, RESERVATION, Seat},
    protocol::{CloseCode, Hello, Latest, Message, Packet, RejectReason, Reply, Request},
    unlock::{Gate, unlock},
    update::{self, UpdateError, UpdateService},
};

/// Takt für alles, was nicht durch Ereignisse ausgelöst wird.
const HOUSEKEEPING: Duration = Duration::from_millis(250);
/// So lange gilt eine Verbindung als frisch, siehe [`Actor::arrived`].
const SETTLING: Duration = Duration::from_secs(1);
/// Wartezeit nach dem ersten Fehlversuch; sie verdoppelt sich bis zum Höchstwert.
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LAST_RETRY: Duration = Duration::from_mins(1);
/// Wer eine andere Version spielt, startet vermutlich bald neu.
const VERSION_RETRY: Duration = Duration::from_secs(10);
/// Nach so vielen Fehlversuchen wird jemand vergessen, den man nur vom
/// Hörensagen kennt.
const HEARSAY_ATTEMPTS: u32 = 5;

struct Peer {
    contact: Contact,
    /// Ob man schon einmal verbunden war. Nur diese Mitglieder werden angezeigt
    /// und gespeichert.
    known: bool,
    link: Option<Link>,
    /// Zeitpunkt des letzten Abbruchs, solange die Verbindung fehlt.
    lost: Option<Instant>,
    version: Option<Version>,
    path: Option<LinkInfo>,
    /// Kürzester Ping auf diesem Weg, also ohne Stau.
    calm: Option<Duration>,
    hosted: Option<MatchInfo>,
    /// Bleiben bei einem Abbruch stehen, damit Downloads danach weitergehen.
    offers: Vec<Offer>,
    /// Für Downloads von diesem Mitglied.
    route: watch::Sender<Route>,
    /// Seit dem Verbinden kam noch keine Nachricht über sein Spiel.
    fresh: bool,
    dial: Dial,
}

/// Stand der eigenen Verbindungsversuche zu einem Mitglied.
struct Dial {
    running: bool,
    next: Instant,
    failures: u32,
    /// Siehe [`Hello::insist`].
    insist: bool,
}

impl Peer {
    fn new(contact: Contact, known: bool) -> Self {
        let route = watch::Sender::new(Route { addr: contact.addr.clone(), link: None });
        Self {
            contact,
            known,
            link: None,
            lost: None,
            version: None,
            path: None,
            calm: None,
            hosted: None,
            offers: Vec::new(),
            route,
            fresh: true,
            dial: Dial { running: false, next: Instant::now(), failures: 0, insist: false },
        }
    }

    fn recently_lost(&self, now: Instant) -> bool {
        self.lost.is_some_and(|since| now.duration_since(since) <= RESERVATION)
    }

    fn retry_later(&mut self) {
        let delay = FIRST_RETRY * 2u32.pow(self.dial.failures.min(6));
        self.dial.failures = self.dial.failures.saturating_add(1);
        self.dial.next = Instant::now() + delay.min(LAST_RETRY);
    }

    fn send(&self, message: &Message) {
        if let Some(link) = &self.link {
            link.send(message);
        }
    }
}

struct Actor {
    endpoint: Endpoint,
    release: Arc<Release>,
    secret: Secret,
    title: Latest<GroupName>,
    password: watch::Sender<Latest<Password>>,
    /// Ob die Gruppe im LAN erscheinen soll.
    visible: bool,
    /// Ob schon bekannt ist, ob sie ein Passwort hat. Vorher darf sie dort nicht erscheinen,
    /// denn ohne Passwort steht ihr Geheimnis dabei.
    settled: bool,
    /// Zufällig je Lauf, siehe [`Hello::session`].
    session: u64,
    own: Contact,
    port: u16,
    status: GroupStatus,
    peers: BTreeMap<MemberId, Peer>,
    hosted: Option<Hosted>,
    playing: Option<MatchKey>,
    files: Arc<Files>,
    /// So oft werden gerade abgelegte Dateien eingelesen.
    scans: usize,
    invite: Option<InviteInfo>,
    notice: Option<Notice>,
    links: u64,
    events: mpsc::Sender<Event>,
    tasks: TaskTracker,
    cancel: CancellationToken,
}

pub(crate) async fn run(release: Arc<Release>, config: GroupConfig, driver: Driver) {
    // Erst wenn die vorige Gruppe dieses Geräts abgemeldet ist.
    let lease = driver.cancel.run_until_cancelled(config.identity.lease.acquire()).await;
    let Some(Ok(_lease)) = lease else { return };

    let GroupConfig { identity, name, mode, visible_in_lan: visible, entry } = &config;
    let last_port = match entry {
        Entry::Resume(saved) if saved.port != 0 => Some(saved.port),
        _ => None,
    };
    let fail = |reason| {
        driver.view.send_modify(|view| Arc::make_mut(view).status = GroupStatus::Ended(reason));
    };
    let endpoint = match bind(*mode, release.version, &identity.key, last_port).await {
        Ok(endpoint) => endpoint,
        Err(error) => return fail(EndReason::Network(error.to_string())),
    };
    let port = local_port(&endpoint);
    tracing::info!(entry = describe(entry), ?mode, visible, port, "Gruppe");
    let origin = driver.cancel.run_until_cancelled(origin(&endpoint, entry)).await;
    let Origin { secret, status, title, password, settled, peers } = match origin {
        Some(Ok(origin)) => origin,
        ended => {
            endpoint.close().await;
            if let Some(Err(reason)) = ended {
                fail(reason);
            }
            return;
        }
    };
    let me = endpoint.id();
    let peers = peers
        .into_iter()
        .map(|peer| (peer.contact.id(), peer))
        .filter(|&(id, _)| id != me)
        .collect();

    let announcement = lan::announce(&endpoint, *visible);
    let (events, incoming) = mpsc::channel(256);
    let tasks = TaskTracker::new();
    let files = Arc::new(Files::new(release.version, secret));
    let reception = Arc::new(Reception {
        release: release.clone(),
        name: name.clone(),
        secret,
        gate: Gate::new(password.subscribe(), secret),
        updates: UpdateService::default(),
        files: files.clone(),
        events: events.clone(),
        cancel: driver.cancel.clone(),
    });
    tasks.spawn(dial::receive(endpoint.clone(), reception, tasks.clone()));
    let (invites_tx, invites) = watch::channel(None);
    tasks.spawn(driver.cancel.clone().run_until_cancelled_owned(publish_invite(
        endpoint.clone(),
        (release.version, *mode, secret),
        invites_tx,
    )));

    let mut actor = Actor {
        own: Contact { addr: endpoint.addr(), name: name.clone() },
        port,
        endpoint,
        release,
        secret,
        title,
        password,
        visible: *visible,
        settled,
        session: rand::random(),
        status,
        peers,
        hosted: None,
        playing: None,
        files,
        scans: 0,
        invite: None,
        notice: None,
        links: 0,
        events,
        tasks,
        cancel: driver.cancel.clone(),
    };
    actor.publish();
    let leaving = driver.leaving.clone();
    actor.run(driver, incoming, invites).await;

    // Ab jetzt soll dieses Mitglied in keiner LAN-Liste mehr auftauchen.
    drop(announcement);
    if let Ok(services) = actor.endpoint.address_lookup() {
        services.clear();
    }
    let code = if leaving.load(Ordering::Acquire) { CloseCode::Left } else { CloseCode::Offline };
    for link in actor.peers.values().filter_map(|peer| peer.link.as_ref()) {
        link.close(code);
    }
    actor.cancel.cancel();
    actor.endpoint.close().await;
    actor.tasks.close();
    tokio::time::timeout(Duration::from_secs(2), actor.tasks.wait()).await.ok();
}

/// Kurzform für Protokolle.
fn describe(entry: &Entry) -> &'static str {
    match entry {
        Entry::Create => "erstellen",
        Entry::Join(_) => "beitreten",
        Entry::Unlock(..) => "mit Passwort beitreten",
        Entry::Resume(_) => "zurückkehren",
    }
}

/// Womit die Gruppe beginnt, je nachdem, wie man in sie kommt.
struct Origin {
    secret: Secret,
    status: GroupStatus,
    title: Latest<GroupName>,
    password: watch::Sender<Latest<Password>>,
    /// Siehe [`Actor::settled`].
    settled: bool,
    peers: Vec<Peer>,
}

async fn origin(endpoint: &Endpoint, entry: &Entry) -> Result<Origin, EndReason> {
    let join = |invite: &Invite, secret, password: Latest<Password>, settled| Origin {
        secret,
        status: GroupStatus::Connecting,
        title: Latest::default(),
        password: watch::Sender::new(password),
        settled,
        peers: vec![Peer::new(Contact { addr: invite.host.clone(), name: "".into() }, false)],
    };
    Ok(match entry {
        Entry::Create => Origin {
            secret: Secret::generate(),
            status: GroupStatus::Active,
            title: Latest::default(),
            password: watch::Sender::default(),
            settled: true,
            peers: Vec::new(),
        },
        Entry::Join(invite) => join(invite, invite.secret, Latest::default(), false),
        Entry::Unlock(invite, password) => {
            let secret = unlock(endpoint, &invite.host, password.clone()).await?;
            // Den genauen Stand nennt gleich das Mitglied; er ist in jedem Fall neuer.
            let password = Latest { revision: 0, value: password.clone() };
            join(invite, secret, password, true)
        }
        Entry::Resume(saved) => Origin {
            secret: saved.secret,
            status: GroupStatus::Active,
            title: saved.title.clone(),
            password: watch::Sender::new(saved.password.clone()),
            settled: true,
            peers: saved.contacts.iter().map(|c| Peer::new(c.clone(), true)).collect(),
        },
    })
}

impl Actor {
    /// Läuft, bis die Gruppe verlassen wird oder der Beitritt scheitert.
    async fn run(
        &mut self,
        mut driver: Driver,
        mut events: mpsc::Receiver<Event>,
        mut invites: watch::Receiver<Option<InviteInfo>>,
    ) {
        /// Nach längeren Aussetzern (z. B. Standby) wird nicht alles nachgeholt.
        const MAX_LAG: Duration = Duration::from_millis(250);

        let mut simulation = tokio::time::interval(Duration::from_secs(1) / TICK_RATE);
        let mut housekeeping = tokio::time::interval(HOUSEKEEPING);
        housekeeping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let realtime = self.hosted.as_ref().is_some_and(Hosted::is_realtime);
            // Eingaben und Simulationsschritte ändern an der Ansicht nichts.
            let changed = tokio::select! {
                () = driver.cancel.cancelled() => return,
                due = simulation.tick(), if realtime => {
                    if tokio::time::Instant::now().duration_since(due) > MAX_LAG {
                        simulation.reset();
                    }
                    self.simulate(&driver);
                    false
                }
                Some(input) = driver.inputs.recv() => {
                    self.send_input(&input);
                    false
                }
                Some(event) = events.recv() => self.handle_event(event, &driver),
                Some(command) = driver.commands.recv() => {
                    self.handle_command(command);
                    true
                }
                Ok(()) = invites.changed() => {
                    self.invite.clone_from(&invites.borrow_and_update());
                    if let Some(info) = &self.invite {
                        let addresses = &info.invite.host.addrs;
                        tracing::info!(reachability = ?info.reachability, ?addresses, "Eigene Adressen");
                        self.own.addr = info.invite.host.clone();
                        self.share_contacts();
                    }
                    true
                }
                _ = housekeeping.tick() => self.housekeeping(),
            };
            if changed {
                self.inform_transfers();
                let view = self.view();
                driver.view.send_if_modified(|current| {
                    let changed = **current != view;
                    if changed {
                        *current = Arc::new(view);
                    }
                    changed
                });
            }
            if let GroupStatus::Ended(reason) = &self.status {
                tracing::warn!(%reason, "Beitritt gescheitert");
                return;
            }
        }
    }

    /// `true`, wenn sich die Ansicht geändert haben kann.
    fn handle_event(&mut self, event: Event, driver: &Driver) -> bool {
        let current = |peers: &BTreeMap<MemberId, Peer>, peer: MemberId, number: u64| {
            let link = peers.get(&peer).and_then(|peer| peer.link.as_ref());
            link.is_some_and(|link| link.number == number)
        };
        match event {
            Event::Arrived { connection, streams, hello } => {
                self.arrived(connection, streams, hello);
            }
            Event::Dialed { peer, result } => self.dialed(peer, result),
            Event::OtherVersion { contact, version } => self.other_version(contact, version),
            Event::Scanned(result) => self.scanned(result),
            Event::Packet { peer, number, packet } => {
                if current(&self.peers, peer, number) {
                    self.packet(peer, packet, driver);
                }
                return false;
            }
            Event::Message { peer, number, message } => {
                if current(&self.peers, peer, number) {
                    self.message(peer, message);
                }
            }
            Event::Closed { peer, number, departure } => {
                if current(&self.peers, peer, number) {
                    self.disconnected(peer, departure);
                }
            }
        }
        true
    }

    // ----- Mitglieder und Verbindungen -----

    fn linked(&self) -> usize {
        self.peers.values().filter(|peer| peer.link.is_some()).count()
    }

    /// Entscheidet über eine eingehende Verbindung. Wählen beide Seiten
    /// gleichzeitig, muss genau eine Verbindung übrig bleiben.
    fn arrived(&mut self, connection: Connection, streams: Streams, hello: Hello) {
        let id = hello.contact.id();
        let peer = self.peers.get(&id);
        let link = peer.and_then(|peer| peer.link.as_ref());
        let duplicate = match link {
            // Nach einem Neustart der Gegenseite ist die alte Verbindung wertlos. Auf
            // eine ganz frische zu verzichten, obwohl sich beide gerade erst gefunden
            // haben, wäre falsch: Jede Seite könnte dann eine andere behalten.
            Some(link) => {
                let settled = link.since.elapsed() >= SETTLING;
                link.session == hello.session && !(hello.insist && settled)
            }
            None => {
                peer.is_some_and(|peer| peer.dial.running) && self.own.id() < id && !hello.insist
            }
        };
        let limit = if hello.entering { MAX_MEMBERS - 1 } else { MAX_LINKED };
        let full = link.is_none() && self.linked() >= limit;
        let refusal = if duplicate {
            Some(Reply::Duplicate)
        } else if full {
            Some(Reply::Rejected(RejectReason::Full))
        } else {
            None
        };
        if let Some(reply) = refusal {
            tracing::info!(peer = %hello.contact, ?reply, "Verbindung abgelehnt");
            let rejection = dial::reject(connection, streams, reply);
            self.tasks.spawn(self.cancel.clone().run_until_cancelled_owned(rejection));
            return;
        }
        let welcome = Reply::Welcome { session: self.session, contact: self.own.clone() };
        self.connected(connection, streams, hello.session, hello.contact, Some(welcome));
    }

    fn connected(
        &mut self,
        connection: Connection,
        streams: Streams,
        session: u64,
        contact: Contact,
        greeting: Option<Reply>,
    ) {
        let id = contact.id();
        self.links += 1;
        tracing::info!(peer = %contact, incoming = greeting.is_some(), "Verbunden");
        let (link, task) =
            Link::new((self.links, session), connection, streams, greeting, self.events.clone());
        self.tasks.spawn(task);
        let peer = self.peers.entry(id).or_insert_with(|| Peer::new(contact.clone(), true));
        if let Some(previous) = peer.link.replace(link) {
            previous.close(CloseCode::Replaced);
        }
        peer.contact = contact;
        peer.known = true;
        peer.lost = None;
        peer.version = None;
        peer.dial.failures = 0;
        peer.dial.insist = false;
        peer.fresh = true;
        self.status = GroupStatus::Active;
        let current = self.hosted.as_ref().map(|hosted| hosted.info.clone());
        self.send(id, &Message::Match(current));
        self.send(id, &Message::Offers(self.own_offers()));
        self.send(id, &Message::Title(self.title.clone()));
        self.send(id, &Message::Password(self.password.borrow().clone()));
        self.share_contacts();
    }

    /// Ein Gerät mit gültigem Geheimnis nennt seine abweichende Version.
    fn other_version(&mut self, contact: Contact, version: Version) {
        let id = contact.id();
        if version == self.release.version || id == self.own.id() {
            return;
        }
        tracing::info!(peer = %contact, %version, "Andere Version meldet sich");
        // Das Gerät hat neu gestartet, ohne sich abmelden zu können.
        if let Some(link) = self.peers.get(&id).and_then(|peer| peer.link.as_ref()) {
            link.close(CloseCode::Replaced);
            self.disconnected(id, Departure::Interrupted);
        }
        if self.peers.contains_key(&id) || self.peers.len() < MAX_LINKED {
            let peer = self.peers.entry(id).or_insert_with(|| Peer::new(contact.clone(), true));
            peer.contact = contact;
            peer.known = true;
            peer.version = Some(version);
            peer.dial.next = Instant::now() + VERSION_RETRY;
        }
    }

    fn disconnected(&mut self, id: MemberId, departure: Departure) {
        let Some(peer) = self.peers.get_mut(&id) else { return };
        tracing::info!(peer = %peer.contact, ?departure, "Verbindung beendet");
        peer.link = None;
        peer.path = None;
        let now = Instant::now();
        match departure {
            Departure::Interrupted => {
                peer.lost = Some(now);
                peer.dial.next = now + FIRST_RETRY;
                if let Some(hosted) = &mut self.hosted
                    && hosted.lost(id) == Outcome::Changed
                {
                    self.share_match();
                }
            }
            Departure::Offline | Departure::Left => {
                let name = peer.contact.name.clone();
                peer.hosted = None;
                peer.offers.clear();
                peer.dial.next = now + LAST_RETRY;
                if departure == Departure::Left {
                    self.peers.remove(&id);
                    self.notify(format!("{name} hat die Gruppe verlassen"));
                }
                self.gone(id, &name);
            }
        }
    }

    /// Ein Mitglied kommt so bald nicht wieder.
    fn gone(&mut self, id: MemberId, name: &PlayerName) {
        if self.playing.is_some_and(|key| key.starter == id) {
            self.playing = None;
            self.notify(format!("{name} ist nicht mehr da, das Spiel ist beendet"));
        }
        self.apply(id, name, Request::Leave);
    }

    fn dialed(&mut self, id: MemberId, result: Dialed) {
        let joining = self.status == GroupStatus::Connecting;
        let Some(peer) = self.peers.get_mut(&id) else {
            if let Dialed::Linked { connection, .. } = result {
                CloseCode::Offline.close(&connection);
            }
            return;
        };
        peer.dial.running = false;
        tracing::info!(peer = %peer.contact, %result, "Verbindungsversuch");
        match result {
            // Die Gegenseite war schneller. Beide behalten die Verbindung, die das
            // Gerät mit der kleineren Kennung aufgebaut hat.
            Dialed::Linked { connection, session, .. }
                if self.own.id() > id
                    && peer.link.as_ref().is_some_and(|link| {
                        link.session == session && link.since.elapsed() < SETTLING
                    }) =>
            {
                CloseCode::Replaced.close(&connection);
            }
            Dialed::Linked { connection, streams, session, contact } => {
                self.connected(connection, streams, session, contact, None);
            }
            Dialed::Duplicate if peer.link.is_some() => {}
            Dialed::Duplicate => {
                peer.dial.insist = true;
                peer.dial.next = Instant::now() + FIRST_RETRY;
            }
            Dialed::OtherVersion { version, name } => {
                peer.contact.name = name;
                peer.known = true;
                peer.version = Some(version);
                peer.dial.next = Instant::now() + VERSION_RETRY;
                self.status = GroupStatus::Active;
            }
            _ if peer.link.is_some() => {}
            Dialed::Unreachable if joining => {
                self.status = GroupStatus::Ended(EndReason::Unreachable);
            }
            Dialed::Rejected(RejectReason::InvalidInvite) if joining => {
                self.status = GroupStatus::Ended(EndReason::InvalidInvite);
            }
            Dialed::Rejected(RejectReason::Full) if joining => {
                self.status = GroupStatus::Ended(EndReason::Full);
            }
            // Ist inzwischen in einer anderen Gruppe.
            Dialed::Rejected(RejectReason::InvalidInvite) => {
                self.peers.remove(&id);
            }
            Dialed::Rejected(RejectReason::Full) => {
                peer.retry_later();
                self.notify("Die Gruppe ist gerade voll".into());
            }
            Dialed::Unreachable => {
                peer.version = None;
                peer.retry_later();
                if !peer.known && peer.dial.failures >= HEARSAY_ATTEMPTS {
                    self.peers.remove(&id);
                }
            }
        }
    }

    fn dial_missing(&mut self, now: Instant) {
        let entering = self.linked() == 0;
        for (&id, peer) in &mut self.peers {
            if peer.link.is_some() || peer.dial.running || peer.dial.next > now {
                continue;
            }
            peer.dial.running = true;
            let hello = Hello {
                secret: self.secret,
                session: self.session,
                entering,
                insist: std::mem::take(&mut peer.dial.insist),
                contact: self.own.clone(),
            };
            let (endpoint, addr) = (self.endpoint.clone(), peer.contact.addr.clone());
            let (events, version) = (self.events.clone(), self.release.version);
            self.tasks.spawn(self.cancel.clone().run_until_cancelled_owned(async move {
                let result = dial::dial(&endpoint, addr, hello, version).await;
                events.send(Event::Dialed { peer: id, result }).await.ok();
            }));
        }
    }

    fn set_password(&mut self, password: Password) {
        if self.password.send_if_modified(|current| current.set(password)) {
            self.broadcast(&Message::Password(self.password.borrow().clone()));
            self.settled = true;
            self.publish();
        }
    }

    /// Zeigt die Gruppe im LAN, mit Passwort ohne ihr Geheimnis.
    fn publish(&self) {
        if self.visible && self.settled {
            let locked = !self.password.borrow().value.is_empty();
            let version = self.release.version;
            lan::publish(&self.endpoint, version, self.secret, &self.own.name, locked);
        }
    }

    /// Macht alle Verbundenen miteinander bekannt.
    fn share_contacts(&self) {
        let linked = self.peers.values().filter(|peer| peer.link.is_some()).take(MAX_LINKED);
        let contacts: Vec<_> =
            std::iter::once(&self.own).chain(linked.map(|peer| &peer.contact)).cloned().collect();
        self.broadcast(&Message::Contacts(contacts));
    }

    fn learn(&mut self, sender: MemberId, contacts: Vec<Contact>) {
        for contact in contacts.into_iter().take(MAX_LINKED + 1) {
            let id = contact.id();
            if id == self.own.id() {
                continue;
            }
            if let Some(peer) = self.peers.get_mut(&id) {
                // Über sich selbst weiß jeder am besten Bescheid.
                if id == sender || peer.link.is_none() {
                    peer.contact = contact;
                }
                if peer.link.is_none() && !peer.dial.running {
                    peer.dial.next = Instant::now();
                }
            } else if self.peers.len() < 2 * MAX_LINKED {
                self.peers.insert(id, Peer::new(contact, false));
            }
        }
    }

    /// `true`, wenn sich die Ansicht geändert haben kann.
    fn housekeeping(&mut self) -> bool {
        // Der Ping schwankt ständig; angezeigt werden nur ganze Millisekunden.
        let visible = |path: Option<LinkInfo>| path.map(|p| (p.relayed, p.ping.as_millis()));
        let now = Instant::now();
        let mut changed = self.files.takers_changed();
        if let Some(problem) = self.files.take_problem() {
            self.notify(problem);
            changed = true;
        }
        let at_lowest = self.files.is_at_lowest_pace();
        for peer in self.peers.values_mut() {
            let path = peer.link.as_ref().and_then(Link::info);
            if let Some(path) = path
                && peer.path.is_none_or(|previous| previous.relayed != path.relayed)
            {
                let ping = path.ping;
                tracing::info!(peer = %peer.contact, relay = path.relayed, ?ping, "Weg");
                peer.calm = None;
            }
            changed |= visible(path) != visible(peer.path);
            peer.path = path;
            if let Some(LinkInfo { ping, .. }) = path {
                // Bleibt der Ping trotz aller Rücksicht hoch, liegt es nicht an den Übertragungen.
                let drift = if at_lowest { 1.02 } else { 1.0 };
                peer.calm = Some(peer.calm.map_or(ping, |calm| calm.mul_f64(drift).min(ping)));
            }
        }
        self.protect_game();
        let expired: Vec<_> = self
            .peers
            .iter()
            .filter(|(_, peer)| peer.lost.is_some() && !peer.recently_lost(now))
            .map(|(&id, peer)| (id, peer.contact.name.clone()))
            .collect();
        changed |= !expired.is_empty();
        for (id, name) in expired {
            if let Some(peer) = self.peers.get_mut(&id) {
                peer.lost = None;
                peer.hosted = None;
            }
            self.gone(id, &name);
        }
        self.dial_missing(now);
        changed
    }

    fn name_of(&self, member: MemberId) -> PlayerName {
        let peer = self.peers.get(&member);
        peer.map_or_else(|| self.own.name.clone(), |peer| peer.contact.name.clone())
    }

    fn send(&self, member: MemberId, message: &Message) {
        if let Some(peer) = self.peers.get(&member) {
            peer.send(message);
        }
    }

    fn broadcast(&self, message: &Message) {
        let Some(frame) = encode(message) else { return };
        for link in self.peers.values().filter_map(|peer| peer.link.as_ref()) {
            link.send_encoded(frame.clone());
        }
    }

    fn notify(&mut self, text: String) {
        let number = self.notice.as_ref().map_or(0, |notice| notice.number.wrapping_add(1));
        tracing::info!(text, "Meldung");
        self.notice = Some(Notice { number, text });
    }

    // ----- Nachrichten und Spiele -----

    fn message(&mut self, from: MemberId, message: Message) {
        match message {
            Message::Contacts(contacts) => self.learn(from, contacts),
            Message::Match(info) => self.match_news(from, info),
            Message::Title(title) => {
                if title > self.title {
                    self.title = title;
                    // Vielleicht ist der Absender nicht mit allen verbunden.
                    self.broadcast(&Message::Title(self.title.clone()));
                }
            }
            Message::Request { id, request } => {
                if self.hosted.as_ref().is_some_and(|hosted| hosted.info.id == id) {
                    self.apply(from, &self.name_of(from), request);
                }
            }
            Message::Offers(mut offers) => {
                offers.truncate(MAX_OFFERS);
                if let Some(peer) = self.peers.get_mut(&from) {
                    peer.offers = offers;
                }
            }
            Message::Password(password) => {
                let newer = password > *self.password.borrow();
                if newer {
                    self.password.send_replace(password.clone());
                    self.broadcast(&Message::Password(password));
                }
                if newer || !self.settled {
                    self.settled = true;
                    self.publish();
                }
            }
            Message::Refused(id) => {
                if self.playing == Some(MatchKey { starter: from, id }) {
                    self.playing = None;
                    self.notify("Das Spiel ist schon voll".into());
                }
            }
        }
    }

    /// Neuer Stand eines Spiels, das ein anderes Mitglied ausrichtet.
    fn match_news(&mut self, from: MemberId, info: Option<MatchInfo>) {
        let info = info.filter(|info| info.is_plausible(from));
        let me = self.own.id();
        let playing = self.playing.filter(|key| key.starter == from);
        let Some(peer) = self.peers.get_mut(&from) else { return };
        let previous = std::mem::replace(&mut peer.hosted, info.clone());
        let fresh = std::mem::take(&mut peer.fresh);
        let name = peer.contact.name.clone();

        let current = info.as_ref().map(|info| MatchKey { starter: from, id: info.id });
        if playing.is_some() && playing != current {
            self.playing = None;
            self.notify(format!("{name} hat das Spiel beendet"));
        }
        let Some(info) = info else { return };
        let seated = info.seat(me).is_some();
        let request = |request| Message::Request { id: info.id, request };
        if playing == current {
            // Nach einem Abbruch ist der Platz im Echtzeitspiel schon wieder frei, oder
            // die Anmeldung ging verloren.
            let was_seated = previous.is_some_and(|previous| previous.seat(me).is_some());
            if !seated && (was_seated || fresh) {
                self.send(from, &request(Request::Join));
            }
        } else if seated {
            // Die eigene Abmeldung ging verloren.
            self.send(from, &request(Request::Leave));
        }
    }

    /// Führt eine Anfrage an das selbst ausgerichtete Spiel aus.
    fn apply(&mut self, from: MemberId, name: &PlayerName, request: Request) {
        let Some(hosted) = &mut self.hosted else { return };
        let id = hosted.info.id;
        match hosted.handle(from, name, request) {
            Outcome::Unchanged => {
                // Wer etwas Veraltetes schickt, bekommt den aktuellen Stand.
                let info = hosted.info.clone();
                self.send(from, &Message::Match(Some(info)));
            }
            Outcome::Changed => self.share_match(),
            Outcome::Refused => self.send(from, &Message::Refused(id)),
            Outcome::Ended => {
                self.end_own_match();
                if from != self.own.id() {
                    self.notify(format!("{name} hat das Spiel verlassen"));
                }
            }
        }
    }

    fn share_match(&self) {
        self.broadcast(&Message::Match(self.hosted.as_ref().map(|hosted| hosted.info.clone())));
    }

    fn end_own_match(&mut self) {
        if self.hosted.take().is_some() {
            self.share_match();
        }
        if self.playing.is_some_and(|key| key.starter == self.own.id()) {
            self.playing = None;
        }
    }

    fn leave_match(&mut self) {
        let Some(key) = self.playing.take() else { return };
        if key.starter == self.own.id() {
            self.end_own_match();
        } else {
            self.send(key.starter, &Message::Request { id: key.id, request: Request::Leave });
        }
    }

    /// Richtet eine Anfrage an das Spiel, an dem man teilnimmt.
    fn request(&mut self, request: Request) {
        let Some(key) = self.playing else { return };
        if key.starter == self.own.id() {
            self.apply(key.starter, &self.own.name.clone(), request);
        } else {
            self.send(key.starter, &Message::Request { id: key.id, request });
        }
    }

    fn handle_command(&mut self, command: Command) {
        match command {
            Command::Start(kind) => self.start(kind),
            Command::Join(key) => {
                if self.playing == Some(key) {
                    return;
                }
                self.leave_match();
                if self.peers.get(&key.starter).is_some_and(|peer| peer.link.is_some()) {
                    tracing::info!(id = ?key.id, "Spiel beigetreten");
                    self.playing = Some(key);
                    self.request(Request::Join);
                } else {
                    self.notify("Zu diesem Mitglied besteht keine Verbindung".into());
                }
            }
            Command::LeaveMatch => self.leave_match(),
            Command::Rename(name) => {
                if self.title.set(name) {
                    self.broadcast(&Message::Title(self.title.clone()));
                }
            }
            Command::SetPassword(password) => self.set_password(password),
            Command::Play(action) => {
                let info = self.playing.and_then(|key| self.match_info(key));
                if let Some(turn) = info.and_then(MatchInfo::turn) {
                    self.request(Request::Play { turn, action });
                }
            }
            Command::Rematch => self.request(Request::Rematch),
            Command::Begin => self.request(Request::Begin),
            Command::AddBot(level) => self.request(Request::AddBot(level)),
            Command::RemoveBot => self.request(Request::RemoveBot),
            Command::Abort => self.request(Request::Abort),
            Command::Choose(layout) => self.request(Request::Choose(layout)),
            Command::Forget(member) => {
                if self.peers.get(&member).is_some_and(|peer| peer.link.is_none())
                    && let Some(peer) = self.peers.remove(&member)
                {
                    self.gone(member, &peer.contact.name);
                }
            }
            Command::FetchUpdate(member, transfer) => {
                let Some(peer) = self.peers.get(&member) else {
                    return transfer.fail(UpdateError::Unreachable);
                };
                self.tasks.spawn(self.cancel.clone().run_until_cancelled_owned(update::fetch(
                    self.endpoint.clone(),
                    peer.contact.addr.clone(),
                    self.secret,
                    self.release.clone(),
                    transfer,
                )));
            }
            Command::Offer(paths) => {
                self.scans += 1;
                let events = self.events.clone();
                self.tasks.spawn(async move {
                    // Bei großen Ordnern dauert das.
                    let scan = tokio::task::spawn_blocking(move || Source::scan(&paths));
                    let result = scan.await.unwrap_or_else(|error| {
                        tracing::error!(%error, "Einlesen abgestürzt");
                        Err(ScanError::Read(io::Error::other(
                            "unerwarteter Fehler, siehe Protokoll",
                        )))
                    });
                    events.send(Event::Scanned(result)).await.ok();
                });
            }
            Command::Withdraw(id) => {
                self.files.withdraw(id);
                self.share_offers();
            }
            Command::Download { owner, id, folder, driver } => {
                let Some(peer) = self.peers.get(&owner) else {
                    return driver.fail(DownloadError::MemberLeft);
                };
                let offer = peer.offers.iter().find(|offer| offer.id == id);
                let job = Job {
                    endpoint: self.endpoint.clone(),
                    files: self.files.clone(),
                    id,
                    total: offer.map_or(0, |offer| offer.bytes),
                    folder,
                    route: peer.route.subscribe(),
                    cancel: self.cancel.clone(),
                };
                self.tasks.spawn(files::download(job, driver));
            }
            #[cfg(feature = "test-util")]
            Command::Interrupt => {
                self.files.renew();
                for link in self.peers.values().filter_map(|peer| peer.link.as_ref()) {
                    link.close(CloseCode::Replaced);
                }
            }
        }
    }

    fn start(&mut self, kind: GameKind) {
        self.leave_match();
        let hosted = Hosted::new(kind, self.own.id(), self.own.name.clone());
        tracing::info!(?kind, id = ?hosted.info.id, "Spiel gestartet");
        self.playing = Some(MatchKey { starter: self.own.id(), id: hosted.info.id });
        self.hosted = Some(hosted);
        self.share_match();
    }

    fn match_info(&self, key: MatchKey) -> Option<&MatchInfo> {
        let info = if key.starter == self.own.id() {
            self.hosted.as_ref().map(|hosted| &hosted.info)
        } else {
            self.peers.get(&key.starter)?.hosted.as_ref()
        };
        info.filter(|info| info.id == key.id)
    }

    // ----- Dateien -----

    fn own_offers(&self) -> Vec<Offer> {
        self.files.offers().into_iter().map(|(offer, _)| offer).collect()
    }

    fn share_offers(&self) {
        self.broadcast(&Message::Offers(self.own_offers()));
    }

    fn scanned(&mut self, result: Result<Source, ScanError>) {
        self.scans = self.scans.saturating_sub(1);
        let source = match result {
            Ok(source) => source,
            Err(error) => return self.notify(error.to_string()),
        };
        let skipped = source.skipped();
        match self.files.add(source) {
            Ok(offer) => {
                let name = offer.name.as_str();
                self.notify(match skipped {
                    0 => format!("Du bietest jetzt „{name}“ an"),
                    1 => format!("Du bietest „{name}“ an, 1 Eintrag ließ sich nicht aufnehmen"),
                    _ => format!(
                        "Du bietest „{name}“ an, {skipped} Einträge ließen sich nicht aufnehmen"
                    ),
                });
                self.share_offers();
            }
            Err(Refusal::Known) => self.notify("Das bietest du schon an".into()),
            Err(Refusal::Full) => {
                self.notify(format!("Mehr als {MAX_OFFERS} Angebote auf einmal gehen nicht"));
            }
        }
    }

    /// Lässt Übertragungen auf ein laufendes Echtzeitspiel Rücksicht nehmen. Brettspielen macht
    /// eine volle Leitung nichts aus.
    fn protect_game(&self) {
        let game = self.playing.and_then(|key| Some((key, self.match_info(key)?)));
        let Some((key, info)) = game.filter(|(_, info)| info.turn().is_none()) else {
            return self.files.be_gentle(None);
        };
        // Wer das Spiel gestartet hat, hört von allen, die anderen nur von ihm.
        let partners: Vec<_> = if key.starter == self.own.id() {
            info.players.iter().filter_map(Seat::member).collect()
        } else {
            vec![key.starter]
        };
        let delays = partners.iter().filter_map(|member| {
            let peer = self.peers.get(member)?;
            Some(peer.path?.ping.saturating_sub(peer.calm?))
        });
        self.files.be_gentle(Some(delays.max().unwrap_or_default()));
    }

    /// Hält laufende Übertragungen auf dem neuesten Stand.
    fn inform_transfers(&self) {
        for peer in self.peers.values() {
            let link = peer.link.as_ref().map(|link| link.number);
            peer.route.send_if_modified(|route| {
                let changed = route.link != link || route.addr != peer.contact.addr;
                if changed {
                    *route = Route { addr: peer.contact.addr.clone(), link };
                }
                changed
            });
        }
    }

    // ----- Echtzeitspiele -----

    fn simulate(&mut self, driver: &Driver) {
        let Some(hosted) = &mut self.hosted else { return };
        for (member, packet) in hosted.tick() {
            if member == self.own.id() {
                show(packet, driver);
            } else if let Some(link) = self.peers.get_mut(&member).and_then(|p| p.link.as_mut()) {
                link.send_packet(&packet);
            }
        }
    }

    fn packet(&mut self, from: MemberId, packet: Packet, driver: &Driver) {
        match &packet {
            Packet::ArenaInput { .. }
            | Packet::ScrapyardInput { .. }
            | Packet::DerbyInput { .. } => {
                if let Some(hosted) = &mut self.hosted {
                    hosted.input(from, &packet);
                }
            }
            Packet::ArenaSnapshot { id, .. }
            | Packet::ScrapyardSnapshot { id, .. }
            | Packet::DerbySnapshot { id, .. } => {
                if self.playing == Some(MatchKey { starter: from, id: *id }) {
                    show(packet, driver);
                }
            }
        }
    }

    fn send_input(&mut self, input: &Packet) {
        let Some(key) = self.playing.filter(|key| key.id == input.id()) else { return };
        if key.starter == self.own.id() {
            if let Some(hosted) = &mut self.hosted {
                hosted.input(key.starter, input);
            }
        } else if let Some(link) = self.peers.get_mut(&key.starter).and_then(|p| p.link.as_mut()) {
            link.send_packet(input);
        }
    }

    // ----- Ansicht -----

    fn view(&self) -> GroupView {
        let now = Instant::now();
        let me = Member { id: self.own.id(), name: self.own.name.clone(), presence: Presence::Me };
        let others = self.peers.values().filter(|peer| peer.known).map(|peer| Member {
            id: peer.contact.id(),
            name: peer.contact.name.clone(),
            presence: match (&peer.link, peer.version) {
                (Some(_), _) => Presence::Online(peer.path),
                (None, Some(version)) => Presence::OtherVersion(version),
                (None, None) if peer.recently_lost(now) => Presence::Interrupted,
                (None, None) => Presence::Offline,
            },
        });
        let own_match = self.hosted.as_ref().map(|hosted| (self.own.id(), &hosted.info));
        let other_matches =
            self.peers.iter().filter_map(|(&id, peer)| Some((id, peer.hosted.as_ref()?)));
        let known = self.peers.values().filter(|peer| peer.known);
        let own_offers = self.files.offers().into_iter().map(|(offer, takers)| OfferInfo {
            owner: self.own.id(),
            offer,
            takers,
        });
        let other_offers = self.peers.iter().flat_map(|(&owner, peer)| {
            peer.offers.iter().map(move |offer| OfferInfo {
                owner,
                offer: offer.clone(),
                takers: 0,
            })
        });
        GroupView {
            status: self.status.clone(),
            me: self.own.id(),
            name: self.title.value.clone(),
            password: self.password.borrow().value.clone(),
            members: std::iter::once(me).chain(others).collect(),
            matches: own_match
                .into_iter()
                .chain(other_matches)
                .map(|(starter, info)| (MatchKey { starter, id: info.id }, info.clone()))
                .collect(),
            playing: self.playing,
            offers: own_offers.chain(other_offers).collect(),
            scanning: self.scans > 0,
            invite: self.invite.clone(),
            saved: (self.status == GroupStatus::Active).then(|| SavedGroup {
                secret: self.secret,
                port: self.port,
                contacts: known.map(|peer| peer.contact.clone()).take(MAX_LINKED).collect(),
                title: self.title.clone(),
                password: self.password.borrow().clone(),
            }),
            notice: self.notice.clone(),
        }
    }
}

/// Reicht einen Zustand an die Oberfläche weiter. Kommt sie nicht nach, entfällt er.
fn show(packet: Packet, driver: &Driver) {
    match packet {
        Packet::ArenaSnapshot { id, snapshot } => {
            driver.snapshots.try_send((id, snapshot)).ok();
        }
        Packet::ScrapyardSnapshot { id, snapshot } => {
            driver.scrapyard_snapshots.try_send((id, snapshot)).ok();
        }
        Packet::DerbySnapshot { id, snapshot } => {
            driver.derby_snapshots.try_send((id, snapshot)).ok();
        }
        Packet::ArenaInput { .. } | Packet::ScrapyardInput { .. } | Packet::DerbyInput { .. } => {}
    }
}

/// Hält die Einladung aktuell, solange sich Adressen ändern.
async fn publish_invite(
    endpoint: Endpoint,
    (version, mode, secret): (Version, NetworkMode, Secret),
    invites: watch::Sender<Option<InviteInfo>>,
) {
    let mut addresses = endpoint.watch_addr();
    let settled = tokio::time::sleep(Duration::from_secs(iroh::NET_REPORT_TIMEOUT));
    tokio::pin!(settled);
    let mut checking = true;
    let port = local_port(&endpoint);
    loop {
        let address = addresses.get();
        let reachability =
            if mode == NetworkMode::Automatic && address.relay_urls().next().is_some() {
                Reachability::Internet
            } else if checking {
                Reachability::Checking
            } else if address.ip_addrs().any(|address| is_public(address.ip())) {
                Reachability::PublicAddress
            } else {
                Reachability::LanOnly
            };
        let invite = Invite::new(version, address, secret, primary_address());
        let info = InviteInfo { invite, reachability, port };
        invites.send_if_modified(|current| {
            let changed = current.as_ref() != Some(&info);
            if changed {
                *current = Some(info);
            }
            changed
        });
        tokio::select! {
            () = &mut settled, if checking => checking = false,
            changed = addresses.updated() => {
                if changed.is_err() {
                    return;
                }
            }
        }
    }
}
