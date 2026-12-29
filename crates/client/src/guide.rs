//! Name, Kurzbeschreibung und Anleitung jedes Spiels.

use lancenter_games::BoardKind;
use lancenter_net::GameKind;
use macroquad::prelude::*;

use crate::{
    scene::palette::{ACCENT_HOVER, FIELD, MUTED, TEXT},
    ui::{Align, Ui},
};

pub(crate) struct Guide {
    pub name: &'static str,
    /// Eine Zeile für die Liste der Spiele.
    pub summary: &'static str,
    goal: &'static [&'static str],
    /// Je Bedienung die Taste und ihre Wirkung.
    controls: &'static [(&'static str, &'static str)],
    tips: &'static [&'static str],
}

pub(crate) fn guide(kind: GameKind) -> &'static Guide {
    match kind {
        GameKind::Board(BoardKind::ConnectFour) => &CONNECT_FOUR,
        GameKind::Board(BoardKind::Chess) => &CHESS,
        GameKind::Board(BoardKind::Ludo) => &LUDO,
        GameKind::Arena => &ARENA,
        GameKind::Scrapyard => &SCRAPYARD,
        GameKind::Derby => &DERBY,
        GameKind::Race => &RACE,
    }
}

const CONNECT_FOUR: Guide = Guide {
    name: "Vier gewinnt",
    summary: "2 Spieler, alle anderen können zusehen",
    goal: &[
        "Werft abwechselnd Steine ein. Wer zuerst vier eigene in einer Reihe hat, gewinnt:",
        "waagerecht, senkrecht oder schräg.",
    ],
    controls: &[
        ("Mausklick", "Stein in diese Spalte werfen"),
        ("← → und Eingabe", "Spalte wählen und einwerfen"),
        ("1 bis 7", "direkt in diese Spalte werfen"),
    ],
    tips: &[],
};

const CHESS: Guide = Guide {
    name: "Schach",
    summary: "2 Spieler, alle anderen können zusehen",
    goal: &["Setzt den gegnerischen König matt. Es gelten die üblichen Schachregeln."],
    controls: &[
        ("Maus", "Figur anklicken, dann ihr Zielfeld; oder die Figur ziehen"),
        ("Pfeiltasten und Eingabe", "Figur wählen, dann ihr Zielfeld"),
    ],
    tips: &["Das Brett zeigt, welche Figuren ziehen können und wohin."],
};

const LUDO: Guide = Guide {
    name: "Würfelrennen",
    summary: "2 bis 4 Spieler, alle anderen können zusehen",
    goal: &[
        "Bringt eure vier Figuren einmal um das Brett ins Ziel. Mit einer Sechs kommt eine",
        "Figur aus dem Hof, und wer auf einer fremden Figur landet, schickt sie zurück.",
    ],
    controls: &[
        ("Mausklick", "Würfel anklicken zum Würfeln, Figur anklicken zum Ziehen"),
        ("Leertaste oder Eingabe", "würfeln"),
        ("← → und Eingabe", "Figur wählen und ziehen"),
    ],
    tips: &[
        "Wer das Spiel gestartet hat, beginnt die Partie, sobald mindestens zwei da sind.",
        "Wer aufgibt oder geht, scheidet aus; die anderen spielen weiter.",
    ],
};

const ARENA: Guide = Guide {
    name: "Bombenarena",
    summary: "Bis zu 8 Spieler gegeneinander, auch mit Bots",
    goal: &[
        "Sprengt Kisten, sammelt Extras und bleibt als Letzter übrig.",
        "Wer in eine Flamme gerät, scheidet für diese Runde aus, auch durch eigene Bomben.",
    ],
    controls: &[
        ("WASD oder Pfeiltasten", "laufen"),
        ("Linke Maustaste halten", "zum Zeiger laufen, die Figur sucht den Weg selbst"),
        ("Leertaste oder Rechtsklick", "Bombe legen"),
        ("B", "bereit: Die Runde beginnt, sobald es alle sind"),
    ],
    tips: &[
        "Extras aus Kisten geben mehr Bomben, größere Reichweite oder höheres Tempo.",
        "Bots holt, wer das Spiel gestartet hat: rechts, solange keine Runde läuft.",
    ],
};

const SCRAPYARD: Guide = Guide {
    name: "Schrottwache",
    summary: "1 bis 8 Spieler gemeinsam gegen Maschinenwellen",
    goal: &[
        "Haltet den Hof, solange es geht. Abschüsse in schneller Folge ergeben eine Serie:",
        "Sie vervielfacht die Punkte und schaltet neue Waffen frei.",
    ],
    controls: &[
        ("WASD", "fahren"),
        ("Maus oder Pfeiltasten", "zielen; Linksklick, Leertaste oder die Pfeile feuern"),
        ("1 bis 7 oder Mausrad", "Waffe wählen; in der Pause 1 bis 3 für eine Karte"),
        ("E oder Rechtsklick", "Geschütz, Fass, Barrikade oder Mine aufstellen"),
        ("Q", "Granate werfen"),
    ],
    tips: &[
        "Mitspieler ausgefallen? Stell dich drei Sekunden daneben, dann steht er wieder auf.",
        "Grüne Kisten füllen Munition auf. Leuchtende Superkisten bringen ein Geschütz, einen",
        "Bombenregen oder die Atombombe, die alle Maschinen auf dem Hof zerstört.",
        "Jede fünfte Welle führt ein Schredder an. Raus aus den roten Markierungen!",
    ],
};

const DERBY: Guide = Guide {
    name: "Blechschaden",
    summary: "Bis zu 8 Spieler rammen sich, auch mit Bots",
    goal: &[
        "Rammt die anderen, bis nur noch ein Auto fährt oder die Zeit um ist. Punkte gibt es",
        "für angerichteten Schaden, für jeden Abschuss und für den Letzten, der noch fährt.",
    ],
    controls: &[
        ("WASD oder Pfeiltasten", "Gas, Bremse und rückwärts, lenken"),
        ("Leertaste", "Handbremse: Das Heck bricht aus"),
        ("Umschalt", "Nitro zünden"),
        ("Q und E", "Auto wählen, vor dem Start auch mit ← und →"),
        ("B", "bereit: Die Runde beginnt, sobald es alle sind"),
        ("C", "Kamera wechseln"),
    ],
    tips: &[
        "Triff die Seite oder das Heck der anderen. Deine Front hält am meisten aus.",
        "Nitro gibt es fürs Rammen, Driften, Zerstören und für weite Sprünge.",
        "Glas, Buden und Zäune zerspringen, Mauern erst bei hohem Tempo. Langsam prallst du ab.",
        "Fässer, Zapfsäulen und Tanks explodieren und reißen mit, was in der Nähe steht.",
        "Wer zu lange niemanden rammt, wird gewarnt und verliert dann Zustand.",
        "Zwischen den Runden wählt rechts die Arena und holt Bots, wer das Spiel gestartet hat.",
    ],
};

const RACE: Guide = Guide {
    name: "Blechrennen",
    summary: "Bis zu 8 Spieler fahren um die Wette, auch mit Bots",
    goal: &[
        "Fahrt als Erster alle Runden ins Ziel. Jedes Tor muss der Reihe nach durchfahren",
        "werden, das nächste leuchtet grün. Wer eins auslässt, muss zurück. Rammen ist erlaubt.",
    ],
    controls: &[
        ("WASD oder Pfeiltasten", "Gas, Bremse und rückwärts, lenken"),
        ("Leertaste, Umschalt", "Handbremse, bei der das Heck ausbricht, und Nitro"),
        ("R halten", "Auto zurück auf die Fahrbahn setzen; der Schaden bleibt"),
        ("Q und E", "Auto wählen, vor dem Start auch mit ← und →"),
        ("B", "bereit: Die Runde beginnt, sobald es alle sind"),
        ("C", "Kamera wechseln"),
    ],
    tips: &[
        "Vor Kurven bremsen: Vollgas schiebt dich hinaus. In engen Kehren hilft die Handbremse.",
        "Neben der Bahn und an der Leitplanke verlierst du Tempo. Nitro gibt es fürs Rammen und Driften.",
        "Acht Strecken wechseln sich ab. Zwischen den Rennen wählt rechts, wer das Spiel gestartet hat.",
        "Am Seeviadukt kürzt ein Sprung über die Bühne ab, in Innenstadt und Raffinerie ein Weg durch Glas.",
        "Ein Totalschaden beendet das Rennen für dich. Nur allein beim Üben geht es danach weiter.",
        "Ist der Erste im Ziel, bleiben 30 Sekunden. Nach 10 kann der Starter das Rennen beenden (B).",
    ],
};

impl Guide {
    /// Zeigt die Anleitung über dem, was schon zu sehen ist; `true`, sobald man sie schließt.
    pub(crate) fn show(&self, ui: &Ui) -> bool {
        const LEFT: f32 = 240.0;
        const LINE: f32 = 25.0;
        ui.scene("Anleitung");
        ui.card(Rect::new(200.0, 60.0, 880.0, 600.0));
        ui.text(self.name, LEFT, 118.0, 34.0, TEXT, Align::Left);
        ui.text(self.summary, LEFT, 146.0, 16.0, MUTED, Align::Left);
        let mut y = 190.0;
        for line in self.goal {
            ui.text(line, LEFT, y, 17.0, TEXT, Align::Left);
            y += LINE;
        }
        y += 14.0;
        for (keys, effect) in self.controls {
            ui.panel(Rect::new(LEFT, y, 800.0, 28.0), FIELD);
            ui.text(keys, LEFT + 14.0, y + 19.0, 16.0, ACCENT_HOVER, Align::Left);
            ui.text(effect, LEFT + 270.0, y + 19.0, 16.0, TEXT, Align::Left);
            y += 32.0;
        }
        y += 24.0;
        for line in self.tips {
            ui.text(line, LEFT, y, 16.0, MUTED, Align::Left);
            y += LINE;
        }
        ui.button(Rect::new(540.0, 606.0, 200.0, 40.0), "Schließen", true)
            || ui.key_pressed(KeyCode::Escape)
    }
}
