//! Vom Anbieter zum Empfänger, ohne Netzwerk dazwischen.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "Testcode")]

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

mod common;

use common::noise;
use lancenter_files::{
    BlockError, BlockHeader, BlockReader, HEADER_LENGTH, MAX_BLOCK, Manifest, Source, Store,
    StoreError,
};
use tempfile::TempDir;

/// Ordner mit allem, was schwierig ist: leere Dateien und Ordner am Anfang, dazwischen und am
/// Ende, winzige und große Dateien.
fn sample() -> (TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("Mods");
    fs::create_dir_all(root.join("a/leer")).unwrap();
    fs::create_dir_all(root.join("z/ganz am Ende")).unwrap();
    fs::write(root.join("a/0.txt"), "").unwrap();
    for number in 0..100 {
        fs::write(root.join(format!("a/{number:03}.txt")), format!("Datei {number}")).unwrap();
    }
    fs::write(root.join("groß.bin"), noise(20 * MAX_BLOCK + 17)).unwrap();
    fs::write(root.join("nullen.bin"), vec![0; 2 * MAX_BLOCK]).unwrap();
    fs::write(root.join("z/leer.txt"), "").unwrap();
    (folder, root)
}

fn scan(root: &Path) -> Arc<Source> {
    Arc::new(Source::scan(&[root.to_owned()]).unwrap())
}

/// Alle Pfade unter einem Ordner mit Inhalt; `None` steht für einen Ordner.
fn contents(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut found = BTreeMap::new();
    let mut open = vec![root.to_owned()];
    while let Some(folder) = open.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let content = path.is_file().then(|| fs::read(&path).unwrap());
            if content.is_none() {
                open.push(path.clone());
            }
            found.insert(path.strip_prefix(root).unwrap().to_owned(), content);
        }
    }
    found
}

fn split(block: &[u8]) -> (BlockHeader, Vec<u8>) {
    let (header, body) = block.split_first_chunk::<HEADER_LENGTH>().unwrap();
    (BlockHeader::decode(*header).unwrap(), body.to_vec())
}

/// Überträgt höchstens so viele Blöcke. `true`, wenn alles da ist.
fn transfer(source: &Arc<Source>, store: &mut Store, blocks: usize) -> bool {
    let mut reader = BlockReader::new(source.clone(), store.position()).unwrap();
    for _ in 0..blocks {
        let Some(block) = reader.next_block().unwrap() else { return true };
        let (header, body) = split(&block);
        store.write(header, body).unwrap();
    }
    store.position() == source.manifest().bytes()
}

fn received(source: &Source) -> Manifest {
    Manifest::unpack(&source.manifest().pack().unwrap(), source.id()).unwrap()
}

#[test]
fn everything_arrives_unchanged_and_nothing_else_remains() {
    let (_keep, root) = sample();
    let source = scan(&root);
    let target = tempfile::tempdir().unwrap();
    for name in ["Mods", "Mods (2)"] {
        let mut store = Store::create(target.path(), received(&source)).unwrap();
        assert!(transfer(&source, &mut store, usize::MAX));
        assert_eq!(store.finish().unwrap(), target.path().join(name));
        assert_eq!(contents(&root), contents(&target.path().join(name)));
    }
    assert_eq!(fs::read_dir(target.path()).unwrap().count(), 2);
    // Auch die Änderungszeit, sonst hätte ein weitergereichter Ordner eine andere Kennung.
    assert_eq!(scan(&target.path().join("Mods")).id(), source.id());
}

#[test]
fn interruptions_and_restarts_cost_nothing_but_time() {
    let (_keep, root) = sample();
    let source = scan(&root);
    let target = tempfile::tempdir().unwrap();
    let mut store = Store::create(target.path(), received(&source)).unwrap();
    let mut restarts = 0;
    while !transfer(&source, &mut store, 1) {
        let position = store.position();
        let mut secured = restarts % 2 == 0;
        if secured {
            let started = Instant::now();
            store.save().unwrap();
            // Länger sichert `save` nicht; auf einer langsamen Platte fehlt dann etwas.
            secured = started.elapsed() < Duration::from_secs(1);
        }
        assert!(!Store::is_stopped(target.path(), source.id()));
        drop(store);
        assert!(Store::is_stopped(target.path(), source.id()));
        store = Store::resume(target.path(), source.id()).unwrap().unwrap();
        // Ohne gesicherten Stand geht es beim vorigen weiter.
        assert!(store.position() == position || !secured);
        restarts += 1;
        if restarts % 2 == 0 {
            transfer(&source, &mut store, 1);
        }
    }
    assert!(restarts > 10);
    let result = store.finish().unwrap();
    assert_eq!(contents(&root), contents(&result));
}

#[test]
fn files_lost_in_a_power_failure_are_loaded_again() {
    let (_keep, root) = sample();
    let source = scan(&root);
    let target = tempfile::tempdir().unwrap();
    let mut store = Store::create(target.path(), received(&source)).unwrap();
    transfer(&source, &mut store, 4);
    store.save().unwrap();
    drop(store);
    let staging = fs::read_dir(target.path()).unwrap().next().unwrap().unwrap().path();
    fs::write(staging.join("inhalt/Mods/a/050.txt"), "").unwrap();

    let mut store = Store::resume(target.path(), source.id()).unwrap().unwrap();
    assert!(store.position() < 1000);
    assert!(transfer(&source, &mut store, usize::MAX));
    assert_eq!(contents(&root), contents(&store.finish().unwrap()));
}

#[test]
fn several_items_share_a_folder_and_files_keep_their_extension() {
    let folder = tempfile::tempdir().unwrap();
    let paths = ["eins.tar.gz", "zwei"].map(|name| folder.path().join(name));
    for path in &paths {
        fs::write(path, "Inhalt").unwrap();
    }
    let target = tempfile::tempdir().unwrap();
    let load = |paths: &[PathBuf]| {
        let source = Arc::new(Source::scan(paths).unwrap());
        let mut store = Store::create(target.path(), received(&source)).unwrap();
        assert!(transfer(&source, &mut store, usize::MAX));
        let path = store.finish().unwrap();
        path.file_name().unwrap().to_str().unwrap().to_owned()
    };
    assert_eq!(load(&paths[..1]), "eins.tar.gz");
    assert_eq!(load(&paths[..1]), "eins.tar (2).gz");
    assert_eq!(load(&paths), "eins.tar.gz und 1 weitere");
    assert!(target.path().join("eins.tar.gz und 1 weitere/zwei").is_file());
}

#[test]
fn a_file_changed_meanwhile_is_never_mixed_up() {
    let (_keep, root) = sample();
    let source = scan(&root);
    let read_all = |position| {
        let mut reader = BlockReader::new(source.clone(), position).unwrap();
        loop {
            match reader.next_block() {
                Ok(Some(_)) => {}
                Ok(None) => return Ok(()),
                Err(error) => return Err(error),
            }
        }
    };
    read_all(0).unwrap();
    fs::write(root.join("groß.bin"), noise(20 * MAX_BLOCK + 18)).unwrap();
    assert!(matches!(read_all(0), Err(BlockError::Changed)));
    fs::remove_file(root.join("groß.bin")).unwrap();
    assert!(matches!(read_all(0), Err(BlockError::Changed)));
    // Was danach kommt, ist unverändert.
    read_all(source.manifest().bytes() - 10).unwrap();
}

#[test]
fn too_much_or_damaged_data_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a");
    fs::write(&path, "abc").unwrap();
    let source = scan(&path);
    let target = tempfile::tempdir().unwrap();
    let block = BlockReader::new(source.clone(), 0).unwrap().next_block().unwrap().unwrap();
    let (header, body) = split(&block);
    let mut store = Store::create(target.path(), received(&source)).unwrap();
    store.write(header, body.clone()).unwrap();
    assert!(matches!(store.write(header, body), Err(StoreError::Damaged)));

    let store = Store::create(target.path(), received(&source));
    assert!(matches!(store, Err(StoreError::Busy)));
}

#[test]
fn unfinished_downloads_can_be_discarded() {
    let (_keep, root) = sample();
    let source = scan(&root);
    let target = tempfile::tempdir().unwrap();
    let mut store = Store::create(target.path(), received(&source)).unwrap();
    transfer(&source, &mut store, 2);
    assert!(matches!(store.finish(), Err(StoreError::Damaged)));
    Store::clean_up(target.path());
    assert_eq!(fs::read_dir(target.path()).unwrap().count(), 1);
    Store::discard_stopped(target.path(), source.id()).delete();
    assert_eq!(fs::read_dir(target.path()).unwrap().count(), 0);
    assert!(Store::resume(target.path(), source.id()).unwrap().is_none());
}
