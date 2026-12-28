//! Dateien anbieten und laden, zum Messen zwischen zwei Rechnern.

use std::{collections::BTreeMap, path::PathBuf, time::Instant};

use lancenter_files::text;
use lancenter_net::{ContentId, Download, DownloadState, Group, GroupView, MemberId, Steadiness};

#[derive(Default)]
pub(crate) struct Courier {
    /// Wird einmal angeboten.
    pub offer: Vec<PathBuf>,
    /// Dorthin wird alles geladen, was andere anbieten.
    pub fetch: Option<PathBuf>,
    downloads: BTreeMap<(MemberId, ContentId), Fetched>,
}

struct Fetched {
    name: String,
    started: Instant,
    /// `None`, sobald das Ergebnis ausgegeben ist.
    download: Option<Download>,
}

impl Courier {
    pub(crate) fn work(&mut self, group: &Group, view: &GroupView) {
        if !self.offer.is_empty() {
            group.offer(std::mem::take(&mut self.offer));
        }
        let Some(folder) = &self.fetch else { return };
        for info in view.offers.iter().filter(|info| info.owner != view.me) {
            let offer = &info.offer;
            self.downloads.entry((info.owner, offer.id)).or_insert_with(|| Fetched {
                name: offer.name.as_str().into(),
                started: Instant::now(),
                download: Some(group.download(info.owner, offer.id, folder.clone())),
            });
        }
    }

    pub(crate) fn report(&mut self, view: &GroupView) {
        for info in view.offers.iter().filter(|info| info.owner == view.me) {
            println!("  Angebot {}: {} laden", info.offer.name.as_str(), info.takers);
        }
        for fetched in self.downloads.values_mut() {
            let Some(download) = &fetched.download else { continue };
            let progress = download.progress();
            let speed = &progress.speed;
            let status = match &progress.state {
                DownloadState::Connecting => "ohne Verbindung".into(),
                DownloadState::Loading => text::rate(speed.current),
                DownloadState::Finishing => "wird abgeschlossen".into(),
                DownloadState::Done(path) => format!("fertig: {}", path.display()),
                DownloadState::Failed(error) => format!("gescheitert: {error}"),
            };
            let steadiness = match speed.steadiness {
                None => "",
                Some(Steadiness::Steady) => ", stabil",
                Some(Steadiness::Unsteady) => ", schwankend",
                Some(Steadiness::Interrupted) => ", unterbrochen",
            };
            println!(
                "  {} nach {:.0} s: {} von {}, {status}{steadiness}, {}, {} Unterbrechungen",
                fetched.name,
                fetched.started.elapsed().as_secs_f32(),
                text::size(progress.done),
                text::size(progress.total),
                speed.remaining.map_or_else(|| "Restzeit unbekannt".into(), text::remaining),
                speed.interruptions,
            );
            if !download.is_running() {
                fetched.download = None;
            }
        }
    }
}
