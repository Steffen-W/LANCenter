//! Netzwerkschicht von `LANCenter`.
//!
//! Die Mitglieder einer Gruppe sind gleichberechtigt und alle direkt miteinander
//! verbunden. Wer neu dazukommt, braucht nur den Einladungscode eines Mitglieds
//! und lernt darüber die anderen kennen. Transport, Verschlüsselung (TLS 1.3) und
//! Hole Punching übernimmt [`iroh`].
//!
//! Die Oberfläche arbeitet ausschließlich mit [`Net`], [`Group`], [`LanBrowser`]
//! und [`Profile`]; alles Asynchrone bleibt in diesem Crate.

mod actor;
mod contact;
mod dial;
mod endpoint;
mod files;
mod group;
mod invite;
mod lan;
mod link;
mod matches;
mod profile;
mod protocol;
mod recipient;
mod unlock;
mod update;

use std::{io, sync::Arc, time::Duration};

pub use lancenter_files::{ContentId, HISTORY, Speed, Steadiness};
use lancenter_update::Release;
use tokio::runtime::Runtime;
use tokio_util::{sync::CancellationToken, task::TaskTracker};

pub use contact::SavedGroup;
pub use endpoint::{NetworkMode, PORT};
pub use files::{Download, DownloadError, DownloadState, MAX_OFFERS, Offer, OfferName, Progress};
pub use group::{
    EndReason, Entry, Group, GroupConfig, GroupStatus, GroupView, InviteInfo, MAX_MEMBERS,
    MatchKey, Member, MemberId, Notice, OfferInfo, Presence, Reachability,
};
pub use invite::{Invite, InviteError};
pub use lan::{LanBrowser, LanGroup};
pub use link::LinkInfo;
pub use matches::{GameKind, MatchId, MatchInfo, Occupant, Seat, Stage};
pub use profile::{Identity, Profile};
pub use protocol::{
    GroupName, MAX_GROUP_NAME_CHARS, MAX_NAME_CHARS, MAX_PASSWORD_CHARS, Password, PlayerName,
};
pub use update::{Transfer, TransferState, UpdateError};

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

    /// Erstellt eine Gruppe, tritt einer bei oder kehrt in sie zurück.
    pub fn enter(&self, config: GroupConfig) -> Group {
        let (group, driver) = group::channel(config.identity.id(), config.name.clone());
        self.spawn(actor::run(self.release.clone(), config, driver));
        group
    }

    /// Sucht Gruppen im lokalen Netzwerk, bis der [`LanBrowser`] verworfen wird.
    pub fn browse_lan(&self) -> LanBrowser {
        let cancel = CancellationToken::new();
        let (browser, publisher) = lan::channel(cancel.clone());
        self.spawn(lan::browse(self.release.version, publisher, cancel));
        browser
    }

    /// Wartet, bis sich verlassene Gruppen abgemeldet haben.
    /// Vorher müssen alle [`Group`]s verworfen sein.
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
