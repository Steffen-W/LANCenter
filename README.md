# LANCenter

Zusammen spielen im LAN und übers Internet, ohne Konto, Lobby-Server oder VPN. Man
verbindet sich einmal zu einer Gruppe und startet darin beliebig viele Spiele.

| Spiel | Spieler |
|---|---|
| Vier gewinnt | 2, alle anderen können zusehen |
| Schach | 2, alle anderen können zusehen |
| Würfelrennen (würfeln, schlagen und als Erster vier Figuren ins Ziel bringen) | 2 bis 4, alle anderen können zusehen |
| Bombenarena (Kisten sprengen, Extras sammeln, als Letzter übrig bleiben) | bis zu 8, auf Wunsch mit Bots; allein zum Üben |
| Schrottwache (gemeinsam einen Recyclinghof gegen Wellen von Maschinen halten) | 1 bis 8 |
| Blechschaden (Autos rammen, bis nur noch eines fährt) | bis zu 8, auf Wunsch mit Bots; allein zum Üben |
| Blechrennen (dieselben Autos auf acht Strecken, Rammen erlaubt) | bis zu 8, auf Wunsch mit Bots; allein auf Zeit |

## Spielen

1. **„Neue Gruppe / Spiel starten“**, „Einladung kopieren“ und zum Beispiel über Discord schicken.
2. Die anderen kopieren die Nachricht und klicken auf der Startseite in das Feld
   **„Einladung hier einfügen“** oder drücken Strg+V. Text rund um den Code stört nicht.
   Im LAN erscheinen Gruppen von selbst in der Liste.
3. Jeder kann ein Spiel starten, die anderen klicken auf **„Mitspielen“**. **„Anleitung“**
   neben jedem Spiel erklärt Ziel und Steuerung.

Das Würfelrennen wartet auf seine Mitspieler: Wer es gestartet hat, beginnt die Partie
mit **„Los geht's“**, sobald mindestens zwei da sind. Wer später kommt, sieht zu. Geht
jemand mitten in der Partie, spielen die anderen sie zu Ende.

Jede Gruppe steht danach rechts auf der Startseite unter **„Deine Gruppen“**. Beim nächsten
Mal genügt dort **„Öffnen“**, sobald ein anderes Mitglied online ist. Man kann zu mehreren
Gruppen gehören, ist aber immer nur in einer online. Damit man sie unterscheiden kann, ändert
in der Gruppe ein Klick auf ihren Namen oben links diesen für alle.

In der Bombenarena, in Blechschaden und im Blechrennen füllt, wer das Spiel gestartet
hat, freie Plätze mit Bots: Solange keine Runde läuft, holt unter dem Spielstand ein Klick auf
**leicht**, **mittel** oder **schwer** hinter „Bot hinzufügen“ einen Bot dieser Stufe,
**„Bot entfernen“** schickt den zuletzt gekommenen wieder weg. Bots spielen um Punkte wie alle
anderen. Ist jeder Platz besetzt und ein Mensch will mitspielen, macht ein Bot Platz.

In diesen drei Spielen beginnt eine Runde erst, wenn alle mit **B** bereit sind; Bots sind es
immer. Wer das Spiel gestartet hat, kann auch ohne die anderen beginnen. Allein spielt man
frei, ohne Runden.

In der Gruppe sind alle gleichberechtigt. Geht jemand, bleibt sie für die anderen
bestehen, auch wenn es der Ersteller war. Nur ein laufendes Spiel endet, wenn der geht,
der es gestartet hat. Reißt eine Verbindung ab, bleibt der Platz am Brett 45 Sekunden
reserviert.

- **„Zur Startseite“ oder Programm schließen:** Man ist offline, gehört aber weiter dazu.
  Laufende Übertragungen halten an, und eigene Dateiangebote enden.
  Eine Gruppe, in der sonst niemand ist, wird nicht gemerkt; ihr Code gilt dann nicht mehr.
- **× neben der Gruppe auf der Startseite:** Man verlässt sie nach einer Rückfrage und braucht
  für die Rückkehr einen Code. Wer dann gerade nicht erreichbar ist, sieht einen weiter als
  offline und kann den Eintrag in seiner Mitgliederliste mit × entfernen.

Der Code gilt, solange es die Gruppe gibt, und enthält IP-Adressen. Er gehört deshalb
nur in private Kanäle. Mitglieder lassen sich nicht aussperren: Wer jemanden nicht mehr
dabeihaben will, erstellt eine neue Gruppe.

### Passwort im LAN

Jede Gruppe ist im LAN sichtbar, und ohne Passwort kann dort jeder beitreten. Wer das nicht will,
setzt es in der Gruppe unter der Mitgliederliste. Es gilt für die ganze Gruppe, alle Mitglieder
sehen es und können es ändern. Ein leeres Feld entfernt es. Wer eine Einladung hat, braucht kein
Passwort.

### Dateien teilen

Dateien und Ordner einfach ins Fenster ziehen, auch mitten im Spiel, oder in der Gruppe mit
Strg+V einfügen. Alle in der Gruppe sehen das Angebot unter **„Dateien“** und holen es mit
**„Laden“**. Es landet im Ordner `LANCenter` unter den eigenen Downloads; vorhandene Dateien
werden nie überschrieben.

- Der Inhalt bleibt auf dem Rechner, der ihn anbietet, und wird erst beim Laden gelesen. Wer
  anbietet, muss also online bleiben und darf die Dateien so lange nicht ändern.
- Reißt die Verbindung ab, etwa im Zug, wartet der Download und macht von selbst an derselben
  Stelle weiter. „Abbrechen“ löscht, was schon da ist.
- Auch nach einem Neustart des Programms geht es von selbst weiter. Dabei zählt, was sicher auf
  der Festplatte liegt; bei sehr vielen kleinen Dateien kann ein Teil noch einmal kommen. Hat der
  Anbieter neu gestartet, muss er dasselbe noch einmal anbieten.
- Während des Ladens zeigt ein Verlauf die Geschwindigkeit der letzten zwei Minuten. Gelbe
  Striche sind Sekunden, in denen nichts ankam.
- Ein laufendes Echtzeitspiel hat Vorrang: Steigt sein Ping, werden Übertragungen auf diesem
  Rechner langsamer. Mehr als 2 MB/s nutzen sie währenddessen nie.
- Jedes Mitglied kann bis zu 8 Angebote machen. Verknüpfungen (Symlinks) werden ausgelassen.

### Das Menü im Spiel

**Esc** öffnet in jedem Spiel dasselbe Menü: Anleitung, Lautstärke und „Spiel verlassen“, dazu,
was zum Spiel gehört: „Aufgeben“ in Schach und Würfelrennen, die Kamera in Blechschaden und
Blechrennen und für den Starter „Runde abbrechen“. Das Spiel läuft dahinter weiter, nimmt aber
keine Eingaben an.

### Tastatur

| Taste | Wirkung |
|---|---|
| Tab, Umschalt+Tab, Pfeiltasten | Auswahl bewegen, in Menüs auch mit WASD |
| ← und → | einen Wert wie die Lautstärke ändern |
| Eingabe, Leertaste | auslösen |
| Strg+V im Startmenü | kopierte Einladung einfügen und beitreten |
| Strg+C in der Gruppe | Einladung kopieren |
| Strg+V in der Gruppe | kopierte Dateien und Ordner anbieten |
| Esc im Spiel | Menü öffnen, darin eine Ebene zurück |

Auf dem Mac gilt Cmd statt Strg.

## Braucht es einen Server?

| Situation | Verbindung |
|---|---|
| LAN | direkt, auch ganz ohne Internet |
| Einer der beiden direkt erreichbar (IPv6, UPnP oder Portfreigabe für UDP 47800) | direkt, kein Server nötig |
| Beide hinter gewöhnlichen Routern | direkt; ein Relay hilft beim Aufbau |
| Direktverbindung unmöglich | über das Relay, Ende-zu-Ende verschlüsselt |

Relays sind die öffentlichen Server des Iroh-Projekts: kostenlos, aber ohne Garantie
und nur für Entwicklung und Tests gedacht. Für einen dauerhaften Betrieb sollte ein
[eigenes Relay](https://docs.iroh.computer/iroh-services/relays/self-hosted) her,
einzutragen in `crates/net/src/endpoint.rs`. Mit „Nur Direktverbindung“ wird gar kein
fremder Server angesprochen. Eine Gruppe wieder zu öffnen klappt dann übers Internet nur, wenn
sich die IP-Adresse eines Mitglieds nicht geändert hat; sonst hilft ein neuer Code.

## Updates

Nur gleiche Versionen spielen zusammen. Hat ein Mitglied eine neuere, bietet das
Programm an, sie direkt von dort zu laden. Danach startet es neu und kehrt von selbst in
die Gruppe zurück. Angenommen werden nur neuere Pakete mit der Signatur des Entwicklers,
und vor dem Austausch muss die neue Version beweisen, dass sie auf dem Rechner startet.

Weitergeben kann nur, wer das Paket `lancenter.update` neben dem Programm liegen hat.
In den fertigen Archiven ist es enthalten.

### Beim Entwickeln auf mehreren Rechnern

```sh
scripts/dev.sh
```

Baut den aktuellen Stand für Linux und Windows, auch ohne Commit, startet ihn und kehrt in
die letzte Gruppe zurück. Alle Rechner der Gruppe, auf denen schon ein Entwicklungsstand
läuft, laden ihn von selbst, starten neu und kommen zurück, auch mitten im Spiel. Nach
einer Änderung einfach noch einmal aufrufen; das vorige Programm wird dabei beendet.

Auf einem weiteren Windows-Rechner einmalig `dist/lancenter-dev-windows-x86_64.zip`
entpacken, starten und der Gruppe beitreten.

Entwicklungsstände enden auf `-dev`. Releases bekommen sie nie angeboten, so landet nichts
Unfertiges bei Mitspielern. Umgekehrt bietet ein Entwicklungsstand jedes Release aus der
Gruppe an.

### Neue Version veröffentlichen

1. Änderungen committen.
2. `scripts/release.sh` ausführen.
3. Selbst mit einem Archiv aus `dist/` in die Gruppe gehen. Alle anderen bekommen das
   Update dort angeboten.

Die Version entsteht von selbst: `0.2` steht in `Cargo.toml`, dahinter folgen Datum und
Uhrzeit des Commits; folgt ein zweiter in derselben Minute, zählt die Zahl um eins weiter.
Jeder Commit ist damit eine eigene, neuere Version, und nur gleiche
Versionen spielen zusammen. Anzeige und Protokoll nennen zusätzlich den Commit, etwa
`0.2.202612251935 (1a2b3c4)`; „geändert“ dahinter heißt, dass noch etwas nicht committet war.

Das Skript markiert jedes Release mit einem Git-Tag. Es bricht ab, wenn Änderungen nicht
committet sind oder der Stand nicht auf dem vorigen Release aufbaut. Am einfachsten
entstehen Releases deshalb immer auf demselben Branch.

Der Signaturschlüssel liegt außerhalb des Projekts, unter Linux in
`~/.config/lancenter-release/signing.key`. **Unbedingt sichern:** Ohne ihn nimmt keine
installierte Version mehr ein Update an. Wer ihn besitzt, kann allen Spielern
beliebige Programme unterschieben.

## Wenn etwas nicht klappt

**Es erscheint kein Fenster:** LANCenter braucht OpenGL. Meist hilft der aktuelle
Grafiktreiber des Herstellers; über Remotedesktop und in virtuellen Maschinen fehlt
OpenGL oft. Den genauen Grund nennen eine Meldung und das Protokoll.

**Windows warnt vor dem Start:** Das Programm trägt keine gekaufte Signatur, deshalb
meldet sich SmartScreen bei einer frisch heruntergeladenen Datei. „Weitere Informationen“
und dann „Trotzdem ausführen“ startet es. Updates aus der Gruppe sind davon nicht betroffen.

**Windows blockiert den Start ganz:** Das ist Smart App Control in Windows 11. Es kennt kein
„Trotzdem ausführen“ und keine Ausnahmen. Über Programme ohne Signatur entscheidet Microsofts
Cloud für jede Datei neu, deshalb kann eine Version laufen und die nächste nicht. Vermutlich
trifft das auch Updates aus der Gruppe. Dagegen hilft:

- die blockierte `lancenter.exe` als Entwickler
  [bei Microsoft prüfen lassen](https://www.microsoft.com/en-us/wdsi/filesubmission), ohne Garantie
  und nur für genau diese Datei
- Smart App Control ausschalten, unter Windows-Sicherheit → App- und Browsersteuerung. Das senkt
  den Schutz des ganzen Rechners, und unter älteren Ständen von Windows 11 lässt es sich nur durch
  eine Neuinstallation wieder einschalten.
- auf Dauer nur eine gekaufte Signatur

**Das Fenster bleibt schwarz:** LANCenter merkt das kurz nach dem Start und fragt, ob es
mit einfacher Grafik neu starten soll. Hilft auch das nicht, steht im Protokoll unter
„Grafik“, welche Karte und welcher Treiber im Spiel sind.

**Es ist kein Ton zu hören:** Der Regler „Ton“ steht im Startmenü und in der Gruppe
ganz unten, im Spiel heißt er „Lautstärke“ und steht im Menü (Esc). Findet das Programm beim Start keine Tonausgabe, steht der Grund im
Protokoll, und das Spiel läuft stumm weiter.

**Es ruckelt:** „Einfache Grafik“ im Startmenü verzichtet auf geglättete Kanten und
einen Teil der Effekte. Vollständig wirkt das nach dem nächsten Start.

Aus einem Terminal gestartet, erscheinen alle Meldungen auch dort. Windows zeigt dabei
sofort wieder die Eingabezeile; das ist bei Programmen mit Fenster normal.

„Protokolle öffnen“ im Programm zeigt den Ordner mit `lancenter.log` (unter Linux
`~/.config/lancenter/logs`, unter Windows `%APPDATA%\lancenter\config\logs`). Darin stehen
Verbindungen, Abbrüche mit Grund und Abstürze. Am meisten hilft die Datei von allen
Beteiligten. Sie enthält Namen und IP-Adressen, aber keine Einladungscodes oder
Schlüssel. Ältere Einträge liegen in `lancenter.alt.log`; ein zweites gleichzeitig
gestartetes Programm schreibt `lancenter-2.log`.

Eine Ebene höher liegen `identity.key` und `group.txt`. **Diese beiden nie weitergeben.**
Daneben steht in `schrottwache.txt` die Bestenliste der Schrottwache.

## Entwickeln

```sh
scripts/setup.sh          # einmalig: Werkzeuge in .venv und Git-Hooks
source activate.sh        # in jeder neuen Shell
cargo run -p lancenter    # Spiel starten
scripts/dev.sh            # dasselbe, aktualisiert auch die anderen Rechner der Gruppe
cargo test --workspace
```

| Crate | Aufgabe |
|---|---|
| `games` | Regeln der Brettspiele; ohne Netz und Grafik |
| `realtime` | Gemeinsames der Echtzeitspiele: Eingabepuffer, Bewegung, Vorhersage, Glättung; ohne Netz und Grafik |
| `arena` | Regeln und Bots der Bombenarena; ohne Netz und Grafik |
| `scrapyard` | Regeln der Schrottwache; ohne Netz und Grafik |
| `derby` | Fahrphysik, Strecken, Regeln und Bots von Blechschaden und Blechrennen; ohne Netz und Grafik |
| `files` | Dateien einlesen, in Blöcke packen, Teilstände sichern, Tempo messen; ohne Netz und Grafik |
| `net` | Gruppe, Verbindungen, Einladungen, LAN-Suche, Übertragung von Updates und Dateien |
| `update` | signiertes Paketformat, Prüfung und Installation |
| `client` | Oberfläche |
| `headless` | Testspieler für die Kommandozeile |
| `release` | Werkzeug zum Signieren |

`vendor/miniquad` ist eine Kopie der Fensterbibliothek mit kleinen Korrekturen beim Ablegen von
Dateien. Was sich gegenüber dem Original unterscheidet, steht in ihrer `README.md`.

Dem Windows-Archiv liegt `client/assets/LIESMICH-windows.txt` als `LIESMICH.txt` bei. Darin steht,
was das Programm auf dem PC und im Netzwerk tut; ändert sich das, gehört es auch dorthin.

Das Symbol steht in `client/assets/icon/icon.svg`. Nach einer Änderung erzeugt `scripts/icon.sh`
daraus die Dateien für Windows und das Fenster; das braucht ImageMagick. Die Angaben in den
Dateieigenschaften unter Windows setzt `client/build.rs`.

Verbindungen zwischen zwei Rechnern lassen sich ohne Oberfläche testen:

```sh
cargo run -p lancenter-headless -- create --four      # oder --chess, --ludo, --arena, --scrapyard, --derby, --race
cargo run -p lancenter-headless -- join CODE
```

Die Testspieler spielen selbst und melden jede Sekunde, wie es steht und was ankommt.
Mit `--chess` ziehen sie zufällig; `--moves=e7e5,g8f6` gibt die ersten eigenen Züge vor,
um eine bestimmte Stellung zu erreichen. Mit `--ludo` beginnt der Testspieler das
Würfelrennen, sobald jemand mitspielt und einige Sekunden lang niemand mehr dazukam.

Auch Übertragungen lassen sich so messen. `--fetch` lädt alles, was angeboten wird, und meldet
dabei Tempo, Restzeit und Unterbrechungen. Mit `--release` übersetzt, sonst bremst der Rechner:

```sh
cargo run --release -p lancenter-headless -- create --offer=PFAD
cargo run --release -p lancenter-headless -- join --fetch=ORDNER CODE
```

`RUST_LOG=info` oder `RUST_LOG=iroh=debug` zeigt, was im Netzwerk passiert.

### Wie Schrottwache aufgebaut ist

- **Einschläge:** Granaten, Bombenregen und die Angriffe des Schredders sind dasselbe: eine
  markierte Kachel, eine Frist und eine Art, die Umkreis, Schaden und Ziel bestimmt
  (`scrapyard/src/world/strikes.rs`). Ein neuer Angriff ist meist nur eine neue Art.
- **Geschütz:** Es zählt zum Hingestellten. Seine Haltbarkeit schwindet von selbst und ist
  damit seine Restzeit.
- **Verbesserungen:** Welche Karten jemand sieht, folgt aus Runde, Welle, Platz und Stufen.
  Übertragen werden nur die Stufen.
- **Töne:** Sie entstehen beim Start im Code (`client/src/sound`), Dateien gibt es nicht.

Werte der Maschinen stehen in `world/machines.rs`, Wellen und Rettung in `world.rs`, Kisten in
`world/supplies.rs`.

### Wie Blechschaden aufgebaut ist

- **Fahren und Rammen sind getrennt:** Ein Schritt in `derby/src/body.rs` bewegt ein einzelnes
  Auto über Boden, Rand, Pfeiler und Leitplanken. Ihn benutzen Vorhersage und ausrichtender Rechner
  gemeinsam. Zusammenstöße (`contact.rs`) rechnet nur der ausrichtende Rechner.
- **Gelenkt wird vorn:** Der Einschlag der Vorderräder gehört zum Auto und wird mit übertragen.
  Aus ihm und dem Radstand folgt die Kurve, die Hinterachse läuft nach.
- **Fremde Autos** werden bis zu 0,1 s vorausgezeichnet (`interpolation.rs`). Sonst sähe man das
  eigene schon im anderen stecken, bevor der Treffer zählt.
- **Gelände:** Wälle, Schanzen und erhöhte Fahrbahnen stehen in `terrain.rs`. Für eine Stelle und
  die Höhe, aus der man schaut, liefert `Layout::floor` den Boden. So trägt eine Brücke, wer auf ihr
  fährt, und lässt durch, wer unten kommt. Schanzen und Wälle je Schauplatz stehen in `field.rs`.
- **Springen und Kippen:** Ohne Boden unter den Rädern greift weder Lenkung noch Gas. Harte Treffer
  in Seite oder Heck heben ein Auto an und können es umwerfen; es dreht sich von selbst zurück.
- **Autos:** Acht Klassen vom Flitzer bis zur Straßenwalze. Größe, Masse, Tempo, Haftung und
  Panzerung stehen in `class.rs`, die Modelle in `client/src/games/derby/cars.rs`.
- **Bereit:** Eine Runde beginnt erst, wenn alle bereit sind (`Phase::Waiting`); Bots sind es immer.
  Wer das Spiel gestartet hat, kann ohne die anderen beginnen und wählt den Schauplatz: vor dem
  Start sofort, sonst für die nächste Runde. Ohne Wahl geht es reihum. Er kann eine Runde auch
  abbrechen; dann stehen alle wieder am Start und warten. In der Bombenarena ist es ebenso, nur
  ohne Countdown und ohne Wahl des Schauplatzes.
- **Bebauung:** Häuser und alles, was sich kaputt fahren lässt, stehen je Schauplatz in `site.rs`:
  Scheiben, Zäune, Mauern, Buden, Laternen, Hydranten, Zapfsäulen und Tanks. Jedes Stück hat ein
  Tempo, ab dem es bricht; langsamer hält es auf. Übertragen wird nur ein Bit je Stück (`Ruins`),
  Trümmer, Wasser und Feuer leitet jeder Rechner selbst daraus ab. Die Regeln stehen in
  `world/ruin.rs`, die Modelle in `client/src/games/derby/town.rs`.
- **Tafeln:** Unterwegs steht rechts nur, was für die Fahrt zählt. Die Auswahl von Auto,
  Schauplatz und Bots erscheint von selbst, solange keine Runde läuft.
- **Kamera:** Übersicht oder mitfahrend (`client/src/games/derby/camera.rs`). Die Wahl gilt nur für
  einen selbst und bleibt gespeichert.

- **Blechrennen** ist dasselbe Spiel mit anderem Schauplatz (`World::race`). Zustände, Bots und
  Darstellung teilen sich beide; was nur das Rennen braucht, steht in `world/race.rs`.
- **Fahren im Rennen:** Auf Strecken gilt eine eigene Abstimmung (`Tuning::racing` in `class.rs`):
  mehr Tempo, weniger Haftung, längerer Bremsweg. Mit Vollgas schiebt das Auto aus der Kurve, und
  an der Leitplanke verliert es Tempo. Der Test `full_throttle_never_wins_a_race` hält das fest;
  `curve_times` zeigt die Zahlen je Strecke und Auto.
- **Zieleinlauf:** Nach dem Ersten bleiben den anderen 30 s; nach 10 s darf der Starter das Rennen
  beenden (`State::can_end`). Autos im Ziel bleiben verwundbar, behalten aber ihren Platz.
- **Totalschaden:** Wer sein Auto verliert, scheidet aus, und das Wrack verschwindet nach 2 s. Das
  Rennen endet, sobald alle im Ziel oder ausgeschieden sind. Nur wer allein übt, fährt weiter.
- **Hindernisse** stehen nur neben der Fahrbahn, Reifen außen an den Kurven.
- **Zurücksetzen:** Wer R eine halbe Sekunde hält, steht wieder dort, wo er zuletzt auf der Fahrbahn
  war (`Track::resume`), vor dem ersten Tor am Startplatz. Der Schaden bleibt.
- **Strecken** stehen in `track.rs`. Eine Strecke ist eine Liste von Punkten, durch die der Weg
  führt. An wenigen davon (`gates`) steht ein Tor, und nur das jeweils nächste zählt. Es müssen so
  viele sein, dass sich kein Weg übers Gelände lohnt; das prüfen Tests. Fahrbahn, Leitplanken,
  Startplätze und Karte entstehen daraus. `bridge` hebt den Weg an einem Punkt an; Damm, Geländer
  und Durchfahrt entstehen von selbst. Für mehrere Ebenen nennt `heights` die Höhe an jedem Punkt,
  `open` die Abschnitte auf Stützen und `bare` die ohne Geländer. Eine neue Strecke braucht ihre
  Punkte dort und Einträge in `Layout` (`field.rs`).
- **Abkürzungen** (`detours`) sind Fahrbahnen neben dem Weg, die niemand nehmen muss. Dazwischen
  steht kein Tor. Bots bleiben auf dem Weg.
- **Seen** sind Becken im Boden (`Layout::basins`). Wer darin versinkt, steht nach gut einer Sekunde
  wieder auf der Fahrbahn, ohne weiteren Schaden. Die Landschaft dazu zeichnet
  `client/src/games/derby/lake.rs`.

Regeln für Schaden, Hindernisse und den Ablauf der Runden liegen in `world/`.

### Ein Brettspiel hinzufügen

1. Regeln als Modul in `crates/games`, nach dem Vorbild von `connect_four.rs`. Darf
   auch handeln, wer nicht am Zug ist (im Schach: aufgeben), prüft das Spiel selbst,
   wer an der Reihe ist.
2. Einträge in `BoardKind`, `Board` und `Move` (`games/src/lib.rs`) sowie in
   `GameKind::ALL` (`net/src/matches.rs`).
3. Anleitung in `client/src/guide.rs`.
4. Darstellung als eigener Ordner in `client/src/games`, nach dem Vorbild von
   `connect_four`. Körper, Licht, Schatten und Farben für alle Spiele liegen in
   `client/src/scene`, Bedienelemente in `client/src/ui`. Tasten und Maus fragt ein Spiel nur
   über `Ui` ab: Dort verstummen sie, solange das Menü offen ist.
5. Was das Menü im Spiel anbietet: ein Zweig in `client/src/games/pause.rs`.

Fehlt ein Eintrag, meldet das der Compiler; nur `GameKind::ALL` prüft er nicht. Das
Netzwerk braucht keine Änderung: Der Rechner dessen, der das Spiel startet, prüft jeden
Zug und schickt allen den neuen Stand.

Ein Spiel für mehr als zwei folgt dem Würfelrennen (`ludo.rs`): `Board` kennt die
Mitspieler nur nach ihrer Nummer, in der Reihenfolge, in der sie Platz genommen haben.
Muss das Spiel sie kennen, bevor es beginnt, bleibt es offen, bis der Starter mit
`Board::begin` die Partie eröffnet; `Board::leave` entscheidet, ob sie ohne jemanden
weitergeht. Braucht es Zufall, bekommt es ihn mit jedem Zug vom ausrichtenden Rechner
(`die` in `Board::play`) und nie aus dem übertragenen Stand.

### Wie Echtzeitspiele laufen

Der Rechner dessen, der das Spiel startet, simuliert verbindlich mit 60 Schritten pro
Sekunde. Die anderen schicken nur Eingaben, jede in mehreren Paketen, damit ein Verlust
nicht stört. Zurück kommt der vollständige Zustand; er muss in ein einzelnes Datagramm
passen, was ein Test in `net/src/protocol.rs` für den größten möglichen prüft. Die eigene
Figur bewegt sich nach Vorhersage sofort, alles andere erscheint geglättet und minimal
verzögert.

Ein weiteres Spiel ist eine eigene Crate auf der Grundlage von `realtime`, nach dem
Vorbild von `scrapyard`, mit Bots nach dem von `derby`. Dazu kommen Einträge in
`GameKind`, `Stage` und `Realtime` (`net/src/matches.rs`), zwei Pakete in
`net/src/protocol.rs`, ein Kanal in `net/src/group.rs`, die Anleitung in
`client/src/guide.rs`, die Darstellung in `client/src/games` und das Angebot des Menüs in
`client/src/games/pause.rs`.

### Was stabil bleiben muss

Damit alte Versionen sich noch aktualisieren können, dürfen sich diese Formate nicht
ändern: der Einladungscode (`net/src/invite.rs`), die LAN-Bekanntgabe
(`net/src/lan.rs`), der Beitritt mit Passwort (`net/src/unlock.rs`), der Update-Kanal
(`net/src/update.rs`), die gespeicherte Gruppe und die Kontaktdaten (`net/src/contact.rs`)
sowie das Paketformat (`update/src/bundle.rs`).
Tests mit dem Namen `…never_change…` halten sie fest. Alles andere darf sich mit jeder Version ändern.

## Sicherheit

- Jede Verbindung ist mit TLS 1.3 verschlüsselt. Geräte erkennen einander an ihrem
  öffentlichen Schlüssel, daher kann sich niemand dazwischenschalten.
- Beitreten darf nur, wer das zufällige Geheimnis der Gruppe kennt. Ohne Passwort steht es in der
  LAN-Bekanntgabe, und jeder dort kann beitreten. Mit Passwort steht dort nur eine Kennung; das
  Geheimnis gibt ein Mitglied über die verschlüsselte Verbindung heraus, und jeder falsche Versuch
  kostet eine Sekunde.
- Ein Passwort sperrt niemanden aus, der schon in der Gruppe ist oder ihre offene Bekanntgabe
  vorher mitgeschnitten hat. In fremden Netzen also gleich nach dem Erstellen setzen.
- Geräteschlüssel und Gruppen liegen im Benutzerordner (unter Linux `~/.config/lancenter`)
  und sind unter Linux und macOS nur für den eigenen Benutzer lesbar.
- Angebotene Dateien kann jedes Mitglied laden, sonst niemand. Pfade aus dem Netz werden geprüft:
  Ein Download kann nur in seinen eigenen Ordner schreiben. Vor Schadsoftware schützt das nicht.
- Wer ein Spiel startet, dessen Rechner entscheidet verbindlich. Mitspieler schicken nur
  Züge und Tastendrücke; ungültige bleiben ohne Wirkung.
- Der Starter selbst könnte schummeln. Das lässt sich ohne neutralen Server nicht
  verhindern.

## Voraussetzungen

Windows 10 oder neuer, oder Linux (x86-64, glibc 2.17 oder neuer, X11 oder XWayland)
mit OpenGL und der ALSA-Bibliothek `libasound.so.2`, die auf Desktops üblich ist. macOS
wird vom Code unterstützt, muss aber auf einem Mac gebaut werden und ist bisher ungetestet.
