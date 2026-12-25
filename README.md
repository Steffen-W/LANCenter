# LANCenter

Mehrspieler im LAN und übers Internet, ohne Konto, Lobby-Server oder VPN. Ein
Spieler ist Host und verschickt einen Einladungscode, zum Beispiel über Discord.
Derzeit ein Grundgerüst: Bis zu acht Spieler bewegen farbige Figuren (WASD oder
Pfeiltasten). Das eigentliche Spiel baut darauf auf.

## Spielen

1. **Host:** „Spiel erstellen“, dann „Einladung kopieren“ und verschicken.
2. **Mitspieler:** Nachricht kopieren, dann „Mit kopiertem Code beitreten“. Text rund
   um den Code stört nicht.
3. **Im LAN:** Sichtbare Spiele erscheinen automatisch in der Liste.

Der Code enthält die IP-Adressen des Hosts und erlaubt den Beitritt. Er gehört
deshalb nur in private Kanäle. Mit dem Ende der Runde wird er ungültig.

## Braucht es einen Server?

| Situation | Verbindung |
|---|---|
| LAN | direkt, auch ganz ohne Internet |
| Host direkt erreichbar (IPv6, UPnP oder Portfreigabe für UDP 47800) | direkt, kein Server nötig |
| Host und Gast hinter gewöhnlichen Routern | direkt; ein Relay hilft beim Aufbau |
| Direktverbindung unmöglich | über das Relay, Ende-zu-Ende verschlüsselt |

Relays sind die öffentlichen Server des Iroh-Projekts: kostenlos, aber ohne Garantie
und nur für Entwicklung und Tests gedacht. Für einen dauerhaften Betrieb sollte ein
[eigenes Relay](https://docs.iroh.computer/iroh-services/relays/self-hosted) her,
einzutragen in `crates/net/src/endpoint.rs`. Mit „Nur Direktverbindung“ wird gar kein
fremder Server angesprochen.

## Updates

Nur gleiche Versionen spielen zusammen. Bei Unterschieden gibt der mit der neueren
Version sie direkt an den anderen weiter: der Host an einen Gast oder, nach
Zustimmung, ein Gast an den Host. Angenommen werden nur neuere Pakete mit der
Signatur des Entwicklers. Vor dem Austausch muss die neue Version beweisen, dass sie
auf dem Rechner startet.

Weitergeben kann nur, wer das Paket `lancenter.update` neben dem Programm liegen hat.
In den fertigen Archiven ist es enthalten.

### Neue Version veröffentlichen

1. `version` in `Cargo.toml` erhöhen, danach `cargo check` (aktualisiert `Cargo.lock`).
2. `scripts/release.sh` ausführen.
3. Ein Archiv aus `dist/` an einen Mitspieler geben, oder selbst damit spielen. Alle
   anderen aktualisieren sich beim nächsten gemeinsamen Spiel.

Der Signaturschlüssel liegt außerhalb des Projekts, unter Linux in
`~/.config/lancenter-release/signing.key`. **Unbedingt sichern:** Ohne ihn nimmt keine
installierte Version mehr ein Update an. Wer ihn besitzt, kann allen Spielern
beliebige Programme unterschieben.

## Entwickeln

```sh
scripts/setup.sh          # einmalig: Werkzeuge in .venv und Git-Hooks
source activate.sh        # in jeder neuen Shell
cargo run -p lancenter    # Spiel starten
cargo test --workspace
```

| Crate | Aufgabe |
|---|---|
| `core` | Spiellogik, Vorhersage und Glättung; ohne Netz und Grafik |
| `net` | Verbindungen, Einladungen, LAN-Suche, Übertragung von Updates |
| `update` | signiertes Paketformat, Prüfung und Installation |
| `client` | Oberfläche |
| `headless` | Testspieler für die Kommandozeile |
| `release` | Werkzeug zum Signieren |

Verbindungen zwischen zwei Rechnern lassen sich ohne Oberfläche testen:

```sh
cargo run -p lancenter-headless -- host
cargo run -p lancenter-headless -- join CODE
```

`RUST_LOG=info` oder `RUST_LOG=iroh=debug` zeigt, was im Netzwerk passiert.

### Was stabil bleiben muss

Damit alte Versionen sich noch aktualisieren können, dürfen sich diese Formate nicht
ändern: der Einladungscode (`net/src/invite.rs`), die LAN-Bekanntgabe
(`net/src/lan.rs`), der Update-Kanal (`net/src/update.rs`) und das Paketformat
(`update/src/bundle.rs`). Alles andere darf sich mit jeder Version ändern.

## Sicherheit

- Jede Verbindung ist mit TLS 1.3 verschlüsselt. Der Einladungscode enthält den
  öffentlichen Schlüssel des Hosts, daher kann sich niemand dazwischenschalten.
- Beitreten darf nur, wer das zufällige Geheimnis der Runde kennt. Im LAN sichtbare
  Runden stehen dort jedem offen.
- Der Host berechnet das Spiel verbindlich. Mitspieler schicken nur Tastendrücke, und
  zusätzliche Pakete machen niemanden schneller.
- Der Host selbst könnte schummeln. Das lässt sich ohne neutralen Server nicht
  verhindern.

## Voraussetzungen

Windows 10 oder neuer, oder Linux (x86-64, glibc 2.17 oder neuer, X11 oder XWayland)
mit OpenGL. macOS wird vom Code unterstützt, muss aber auf einem Mac gebaut werden und
ist bisher ungetestet.
