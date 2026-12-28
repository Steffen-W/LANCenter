//! Dateien über echte UDP-Verbindungen auf diesem Rechner.

#![allow(clippy::unwrap_used, reason = "Testcode")]

mod common;
#[path = "../../files/tests/common/mod.rs"]
mod data;

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use common::{Device, code, wait_for, wait_online};
use data::noise;
use lancenter_net::{
    ContentId, Download, DownloadError, DownloadState, GameKind, Group, MAX_OFFERS, OfferInfo,
};
use tempfile::TempDir;

/// Zwei verbundene Mitglieder und je ein Ordner.
struct Pair {
    a: Device,
    b: Device,
    group_a: Group,
    group_b: Group,
    source: TempDir,
    target: TempDir,
}

impl Pair {
    fn new() -> Self {
        let [a, b] = ["A", "B"].map(Device::new);
        let group_a = a.create();
        let group_b = b.join(&code(&group_a));
        wait_online(&group_a, &["B"]);
        wait_online(&group_b, &["A"]);
        let [source, target] = [(); 2].map(|()| tempfile::tempdir().unwrap());
        Self { a, b, group_a, group_b, source, target }
    }

    fn file(&self, name: &str, content: &[u8]) -> PathBuf {
        let path = self.source.path().join(name);
        fs::write(&path, content).unwrap();
        path
    }

    fn many_files(&self) -> PathBuf {
        let folder = self.source.path().join("Mods");
        fs::create_dir(&folder).unwrap();
        for number in 0..5000 {
            fs::write(folder.join(format!("{number}.txt")), format!("Datei {number}")).unwrap();
        }
        folder
    }

    /// A bietet etwas an, B sieht es.
    fn offer(&self, path: PathBuf) -> ContentId {
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        self.group_a.offer(vec![path]);
        self.wait_offer(&self.group_b, &name).offer.id
    }

    fn wait_offer(&self, group: &Group, name: &str) -> OfferInfo {
        wait_for("Angebot", || {
            let view = group.view();
            let mut offers = view.offers.iter();
            offers.find(|i| i.owner == self.a.id() && i.offer.name.as_str() == name).cloned()
        })
    }

    fn download(&self, id: ContentId) -> Download {
        self.group_b.download(self.a.id(), id, self.target.path().to_owned())
    }

    fn leftovers(&self) -> usize {
        fs::read_dir(self.target.path()).unwrap().count()
    }
}

/// Spielt, damit Übertragungen auf diesem Gerät langsam genug sind, um einzugreifen.
fn play(group: &Group) {
    group.start_match(GameKind::Arena);
    wait_for("Spiel", || group.view().playing);
    // Die Rücksicht beginnt nicht im selben Moment.
    std::thread::sleep(Duration::from_millis(400));
}

fn finished(download: &Download) -> Result<PathBuf, DownloadError> {
    wait_for("Download", || match download.progress().state {
        DownloadState::Done(path) => Some(Ok(path)),
        DownloadState::Failed(error) => Some(Err(error)),
        _ => None,
    })
}

fn wait_progress(download: &Download, bytes: u64) {
    wait_for("Fortschritt", || (download.progress().done >= bytes).then_some(()));
}

fn contents(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut open = vec![root.to_owned()];
    while let Some(folder) = open.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                open.push(path);
            } else {
                let name = path.strip_prefix(root).unwrap().to_owned();
                found.insert(name, fs::read(path).unwrap());
            }
        }
    }
    found
}

#[test]
fn a_file_and_a_folder_with_thousands_of_files_arrive() {
    let pair = Pair::new();
    let content = noise(20_000_000);
    let file = pair.offer(pair.file("groß.bin", &content));
    let folder = pair.source.path().join("Viele");
    for number in 0..5000 {
        let parent = folder.join((number / 100).to_string());
        fs::create_dir_all(&parent).unwrap();
        fs::write(parent.join(number.to_string()), "x".repeat(number % 700)).unwrap();
    }
    let folder_id = pair.offer(folder.clone());

    let downloads = [file, folder_id].map(|id| pair.download(id));
    let [file, received] = downloads.each_ref().map(|download| finished(download).unwrap());
    assert_eq!(file, pair.target.path().join("groß.bin"));
    assert_eq!(fs::read(file).unwrap(), content);
    assert_eq!(contents(&received), contents(&folder));
    let progress = downloads.map(|download| download.progress());
    assert!(progress.iter().all(|progress| progress.done == progress.total));
    assert_eq!(pair.leftovers(), 2);
}

#[test]
fn an_unreliable_connection_only_costs_time() {
    let pair = Pair::new();
    let content = noise(60_000_000);
    let id = pair.offer(pair.file("Zugfahrt.bin", &content));
    // So langsam, dass sich mittendrin unterbrechen lässt.
    play(&pair.group_b);
    let download = pair.download(id);
    for step in 1..=4 {
        wait_progress(&download, step * 200_000);
        let before = download.progress().done;
        // Mal reißt alles ab, mal beim einen, mal beim anderen.
        if step % 2 == 0 {
            pair.group_a.interrupt();
        } else {
            pair.group_b.interrupt();
        }
        assert!(download.progress().done >= before);
    }
    pair.group_b.leave_match();
    assert_eq!(fs::read(finished(&download).unwrap()).unwrap(), content);
    assert_eq!(pair.leftovers(), 1);
}

#[test]
fn downloads_continue_after_a_restart_of_either_side() {
    let Pair { a, b, group_a, group_b, source, target } = Pair::new();
    let content = noise(30_000_000);
    let path = source.path().join("a.bin");
    fs::write(&path, &content).unwrap();
    group_a.offer(vec![path.clone()]);
    let offered = |group: &Group| {
        wait_for("Angebot", || group.view().offers.first().map(|info| info.offer.id))
    };
    let id = offered(&group_b);
    play(&group_b);
    let download = group_b.download(a.id(), id, target.path().to_owned());
    wait_progress(&download, 300_000);

    // B schließt das Programm mitten im Download, danach startet auch A neu.
    let [saved_a, saved_b] =
        [&group_a, &group_b].map(|group| wait_for("Gruppe", || group.view().saved.clone()));
    drop((download, group_b, group_a));
    let group_a = a.resume(saved_a);
    group_a.offer(vec![path]);
    let group_b = b.resume(saved_b);
    assert_eq!(offered(&group_b), id);

    let download = group_b.download(a.id(), id, target.path().to_owned());
    let first = wait_for("Beginn", || {
        let progress = download.progress();
        (progress.done > 0).then_some(progress.done)
    });
    assert!(first >= 300_000, "{first}");
    assert_eq!(fs::read(finished(&download).unwrap()).unwrap(), content);
}

#[test]
fn several_members_load_at_once_and_newcomers_see_the_offers() {
    let pair = Pair::new();
    let content = noise(5_000_000);
    let id = pair.offer(pair.file("a.bin", &content));
    let c = Device::new("C");
    let group_c = c.join(&code(&pair.group_b));
    assert_eq!(pair.wait_offer(&group_c, "a.bin").offer.id, id);

    play(&pair.group_a);
    let other_target = tempfile::tempdir().unwrap();
    let downloads =
        [pair.download(id), group_c.download(pair.a.id(), id, other_target.path().to_owned())];
    wait_for("beide laden", || (pair.group_a.view().offers.first()?.takers == 2).then_some(()));
    assert!(pair.group_a.view().is_uploading());
    pair.group_a.leave_match();
    for download in &downloads {
        assert_eq!(fs::read(finished(download).unwrap()).unwrap(), content);
    }
    wait_for("niemand lädt", || (!pair.group_a.view().is_uploading()).then_some(()));
}

#[test]
fn withdrawn_changed_and_unknown_offers_fail_with_a_reason() {
    let pair = Pair::new();
    let path = pair.file("a.bin", &noise(30_000_000));
    let id = pair.offer(path.clone());
    play(&pair.group_a);
    let download = pair.download(id);
    wait_progress(&download, 100_000);
    pair.group_a.withdraw(id);
    assert_eq!(finished(&download), Err(DownloadError::Gone));
    wait_for("Angebot verschwindet", || pair.group_b.view().offers.is_empty().then_some(()));
    assert_eq!(pair.leftovers(), 1);
    download.discard();
    wait_for("aufgeräumt", || (pair.leftovers() == 0).then_some(()));
    pair.group_a.leave_match();

    let id = pair.offer(path.clone());
    fs::write(&path, "etwas anderes").unwrap();
    assert_eq!(finished(&pair.download(id)), Err(DownloadError::Changed));

    let stranger = Device::new("Fremder").id();
    let folder = pair.target.path().to_owned();
    let download = pair.group_b.download(stranger, id, folder);
    assert_eq!(finished(&download), Err(DownloadError::MemberLeft));
}

#[test]
fn cancelling_deletes_what_was_loaded() {
    let pair = Pair::new();
    let id = pair.offer(pair.file("a.bin", &noise(30_000_000)));
    play(&pair.group_b);
    let download = pair.download(id);
    wait_progress(&download, 100_000);
    assert_eq!(pair.leftovers(), 1);
    download.discard();
    wait_for("aufgeräumt", || (pair.leftovers() == 0).then_some(()));
}

/// Anlegen und Abschließen laufen in eigenen Threads und dauern bei vielen Dateien.
#[test]
fn cancelling_leaves_nothing_behind_at_any_moment() {
    let pair = Pair::new();
    let id = pair.offer(pair.many_files());
    // Ein Thread kann noch dabei sein, etwas anzulegen, das gleich wieder verschwindet. Leer
    // bleiben muss der Ordner deshalb eine Weile lang.
    let cleaned = |when: &str| {
        let mut calm = 0;
        wait_for(when, || {
            calm = if pair.leftovers() == 0 { calm + 1 } else { 0 };
            (calm > 10).then_some(())
        });
    };
    for delay in 0..40 {
        let download = pair.download(id);
        std::thread::sleep(Duration::from_millis(delay));
        download.discard();
        cleaned("nach kurzer Zeit");
    }
    for _ in 0..5 {
        let download = pair.download(id);
        while download.progress().state != DownloadState::Finishing && download.is_running() {
            std::thread::yield_now();
        }
        if download.is_running() {
            download.discard();
            cleaned("beim Abschließen");
        } else {
            fs::remove_dir_all(finished(&download).unwrap()).unwrap();
        }
    }
}

/// Zwei Mitglieder bieten dasselbe an. Der zweite Download übernimmt, was der erste hinterließ.
#[test]
fn discarding_never_touches_what_another_download_took_over() {
    let pair = Pair::new();
    let path = pair.file("a.bin", &noise(30_000_000));
    let id = pair.offer(path.clone());
    let c = Device::new("C");
    let group_c = c.join(&code(&pair.group_b));
    group_c.offer(vec![path]);
    wait_for("zweites Angebot", || pair.group_b.view().offer(c.id(), id).map(|_| ()));
    play(&pair.group_b);

    let first = pair.download(id);
    wait_progress(&first, 100_000);
    pair.group_a.withdraw(id);
    assert_eq!(finished(&first), Err(DownloadError::Gone));
    let load = || pair.group_b.download(c.id(), id, pair.target.path().to_owned());
    let second = load();
    wait_progress(&second, 200_000);
    // Einer ist gescheitert, der andere kommt gar nicht erst an die Reihe.
    let waiting = load();
    first.discard();
    waiting.discard();
    std::thread::sleep(Duration::from_millis(200));
    drop(second);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(pair.leftovers(), 1);

    let third = load();
    let resumed = wait_for("Beginn", || Some(third.progress().done).filter(|&done| done > 0));
    assert!(resumed >= 200_000, "{resumed}");
}

#[test]
fn loading_again_right_after_cancelling_works() {
    let pair = Pair::new();
    let id = pair.offer(pair.many_files());
    for delay in 0..20 {
        let download = pair.download(id);
        std::thread::sleep(Duration::from_millis(2 * delay));
        download.discard();
        let received = finished(&pair.download(id)).unwrap();
        assert_eq!(fs::read_dir(&received).unwrap().count(), 5000);
        fs::remove_dir_all(received).unwrap();
    }
}

#[test]
fn a_new_connection_never_disturbs_what_is_being_written() {
    let pair = Pair::new();
    let id = pair.offer(pair.many_files());
    for delay in 0..8 {
        let download = pair.download(id);
        std::thread::sleep(Duration::from_millis(5 * delay));
        pair.group_b.interrupt();
        fs::remove_dir_all(finished(&download).unwrap()).unwrap();
        wait_online(&pair.group_b, &["A"]);
    }
}

#[cfg(unix)]
#[test]
fn files_that_become_unreadable_are_reported_to_both_sides() {
    use std::os::unix::fs::PermissionsExt;
    let pair = Pair::new();
    let path = pair.file("a.bin", b"geheim");
    let id = pair.offer(path.clone());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&path).is_ok() {
        return; // Als Administrator ist alles lesbar.
    }
    assert_eq!(finished(&pair.download(id)), Err(DownloadError::Unreadable));
    wait_for("Meldung", || {
        pair.group_a.view().notice.clone().filter(|n| n.text.contains("a.bin“ lässt"))
    });
}

#[test]
fn only_members_can_load() {
    let pair = Pair::new();
    let id = pair.offer(pair.file("geheim.txt", b"geheim"));
    // C kennt A, gehört aber zu einer anderen Gruppe.
    let c = Device::new("C");
    let group_c = c.create();
    let own = lancenter_net::Invite::find_in(&code(&group_c)).unwrap();
    let invite = lancenter_net::Invite::find_in(&code(&pair.group_a)).unwrap();
    let forged = lancenter_net::Invite::with_secret_of(&invite, &own);
    let intruder = Device::new("D");
    let group_d = intruder.enter(lancenter_net::Entry::Join(forged));
    // Bevor der Beitritt scheitert.
    let download = group_d.download(pair.a.id(), id, pair.target.path().to_owned());
    let refused = wait_for("Abweisung", || match download.progress().state {
        DownloadState::Failed(error) => Some(error),
        _ if group_d.view().status != lancenter_net::GroupStatus::Connecting => {
            Some(DownloadError::MemberLeft)
        }
        _ => None,
    });
    assert_eq!(refused, DownloadError::MemberLeft);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(pair.leftovers(), 0);
}

#[test]
fn the_number_of_offers_is_limited() {
    let pair = Pair::new();
    for number in 0..=MAX_OFFERS {
        pair.group_a.offer(vec![pair.file(&number.to_string(), b"x")]);
    }
    let count = |count| {
        wait_for("Angebote", || {
            let view = pair.group_b.view();
            (view.offers.len() == count && !pair.group_a.view().scanning).then_some(())
        });
    };
    count(MAX_OFFERS);
    let id = pair.group_a.view().offers.first().unwrap().offer.id;
    pair.group_a.withdraw(id);
    count(MAX_OFFERS - 1);
    // Wer geht, nimmt seine Angebote mit.
    drop(pair.group_a);
    wait_for("keine Angebote", || pair.group_b.view().offers.is_empty().then_some(()));
    drop(pair.b);
}
