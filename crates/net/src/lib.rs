//! Netzwerkschicht von `LANCenter`.
//!
//! Ein Spieler ist Host, alle anderen verbinden sich per Einladungscode oder
//! über die LAN-Suche direkt mit ihm. Transport, Verschlüsselung (TLS 1.3) und
//! Hole Punching übernimmt [`iroh`].
//!
//! Die Oberfläche arbeitet ausschließlich mit [`Net`], [`Session`] und
//! [`LanBrowser`]; alles Asynchrone bleibt in diesem Crate.

mod client;
mod endpoint;
mod game;
mod host;
mod invite;
mod lan;
mod protocol;
mod session;
mod update;

use std::{io, sync::Arc, time::Duration};

use lancenter_update::{Bundle, Release};
use tokio::runtime::Runtime;
use tokio_util::{sync::CancellationToken, task::TaskTracker};

pub use endpoint::{HOST_PORT, NetworkMode};
pub use host::{HostConfig, HostInfo, Reachability};
pub use invite::{Invite, InviteError};
pub use lan::{LanBrowser, LanGame};
pub use protocol::{MAX_NAME_CHARS, PlayerInfo, PlayerName, RejectReason};
pub use session::{EndReason, LinkInfo, Session, SessionState};
pub use update::{HostUpdate, Transfer, TransferState, UpdateError};

/// Hintergrund-Laufzeit für alle Verbindungen.
pub struct Net {
    runtime: Runtime,
    tasks: TaskTracker,
    release: Arc<Release>,
}

impl Net {
    pub fn new(release: Release) -> io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("lancenter-net")
            .enable_all()
            .build()?;
        Ok(Self { runtime, tasks: TaskTracker::new(), release: Arc::new(release) })
    }

    /// Eröffnet eine Runde. Sie läuft, bis die [`Session`] verworfen wird.
    pub fn host(&self, config: HostConfig) -> Session {
        let (session, driver) = session::channel();
        self.spawn(host::run(self.release.clone(), config, driver));
        session
    }

    /// Tritt einer Runde bei. Die Verbindung endet mit der [`Session`].
    pub fn join(&self, invite: Invite, name: PlayerName, mode: NetworkMode) -> Session {
        let (session, driver) = session::channel();
        self.spawn(client::run(self.release.version, invite, name, mode, driver));
        session
    }

    /// Lädt die neuere Version des Hosts herunter.
    pub fn fetch_update(&self, invite: Invite, name: PlayerName, mode: NetworkMode) -> Transfer {
        self.transfer(update::Task::Fetch, invite, name, mode)
    }

    /// Bietet dem Host das eigene, neuere Paket an.
    pub fn offer_update(
        &self,
        bundle: Bundle,
        invite: Invite,
        name: PlayerName,
        mode: NetworkMode,
    ) -> Transfer {
        self.transfer(update::Task::Offer(bundle), invite, name, mode)
    }

    fn transfer(
        &self,
        task: update::Task,
        invite: Invite,
        name: PlayerName,
        mode: NetworkMode,
    ) -> Transfer {
        let (transfer, driver) = update::channel();
        self.spawn(update::run(task, self.release.clone(), invite, name, mode, driver));
        transfer
    }

    /// Sucht Runden im lokalen Netzwerk, bis der [`LanBrowser`] verworfen wird.
    pub fn browse_lan(&self) -> LanBrowser {
        let cancel = CancellationToken::new();
        let (browser, publisher) = lan::channel(cancel.clone());
        self.spawn(lan::browse(publisher, cancel));
        browser
    }

    /// Wartet, bis beendete Sitzungen sich bei der Gegenseite abgemeldet haben.
    /// Vorher müssen alle Sitzungen verworfen sein.
    pub fn shutdown(self) {
        self.tasks.close();
        let finished = self.runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(4), self.tasks.wait()).await
        });
        if finished.is_err() {
            tracing::warn!("Nicht alle Verbindungen ließen sich rechtzeitig schließen");
        }
        self.runtime.shutdown_background();
    }

    fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) {
        self.tasks.spawn_on(task, self.runtime.handle());
    }
}
