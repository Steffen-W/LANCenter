//! Die besten Runden dieses Rechners.

use std::{fs, path::PathBuf};

use crate::settings;

/// So viele Runden bleiben in der Liste.
const KEPT: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Record {
    pub wave: u16,
    pub score: u64,
    /// Namen der Mitspieler.
    pub crew: String,
}

/// Bestenliste, die beste Runde zuerst.
#[derive(Debug, Default)]
pub(super) struct Records {
    pub best: Vec<Record>,
    /// Platz der zuletzt gespielten Runde, sofern sie es in die Liste geschafft hat.
    pub latest: Option<usize>,
    /// Die laufende Runde zählt und ist noch nicht eingetragen.
    pub pending: bool,
}

impl Records {
    /// Trägt eine Runde ein und speichert. Ein zweites gleichzeitig laufendes Programm
    /// benutzt dieselbe Datei, deshalb zählt immer deren neuester Stand.
    pub(super) fn add(&mut self, record: Record) {
        let file = file();
        let text = file.as_ref().and_then(|file| fs::read_to_string(file).ok());
        self.best = text.map(|text| parse(&text)).unwrap_or_default();
        self.insert(record);
        if let Some(file) = file
            && let Err(error) = fs::write(file, serialize(&self.best))
        {
            tracing::warn!(%error, "Bestenliste nicht gespeichert");
        }
    }

    /// Bei Gleichstand steht die ältere Runde vorn.
    fn insert(&mut self, record: Record) {
        let rank = |record: &Record| (record.wave, record.score);
        let place = self.best.partition_point(|other| rank(other) >= rank(&record));
        self.best.insert(place, record);
        self.best.truncate(KEPT);
        self.latest = (place < KEPT).then_some(place);
    }
}

fn file() -> Option<PathBuf> {
    Some(settings::folder()?.join("schrottwache.txt"))
}

fn serialize(records: &[Record]) -> String {
    let line = |record: &Record| format!("{};{};{}\n", record.wave, record.score, record.crew);
    records.iter().map(line).collect()
}

/// Unlesbare Zeilen werden übergangen.
fn parse(text: &str) -> Vec<Record> {
    let record = |line: &str| {
        let mut parts = line.splitn(3, ';');
        let (wave, score) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
        Some(Record { wave, score, crew: parts.next()?.to_owned() })
    };
    text.lines().filter_map(record).take(KEPT).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(wave: u16, score: u64) -> Record {
        Record { wave, score, crew: "Jörg; Anna".into() }
    }

    #[test]
    fn records_survive_saving_and_skip_damaged_lines() {
        let records = [record(7, 900), record(3, 20)];
        let text = serialize(&records);
        assert_eq!(parse(&text), records);
        assert_eq!(parse(&format!("quatsch\n{text}4;viele;Ben\n")), records);
    }

    #[test]
    fn only_the_best_rounds_stay() {
        let mut records = Records::default();
        for (wave, score, place) in [
            (3, 100, Some(0)),
            (5, 10, Some(0)),
            (3, 200, Some(1)),
            (3, 100, Some(3)),
            (4, 1, Some(1)),
            (2, 999, None),
            (6, 0, Some(0)),
        ] {
            records.insert(record(wave, score));
            assert_eq!(records.latest, place, "Welle {wave}, {score} Punkte");
        }
        let waves: Vec<_> = records.best.iter().map(|record| record.wave).collect();
        assert_eq!(waves, [6, 5, 4, 3, 3]);
    }
}
